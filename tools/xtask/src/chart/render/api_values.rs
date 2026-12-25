//! What the chart refuses of the Platform API's values, by name, and the edge of what it accepts.

use super::cases::{Case, omits, refused, renders, writes};

const CA_VOLUME: &str =
    r#"json:api.extraVolumes=[{"name":"ca","configMap":{"name":"aap-api-ca"}}]"#;

/// The least a deployment must say: the chart ships a default for none of these, so without one of them it does not render. Each is
/// the value and what the chart says without it.
pub const LEAST: [(&str, &str); 5] = [
    (
        "api.config.oidc.issuer=https://keycloak.example.com/realms/x",
        "api.config.oidc.issuer is required",
    ),
    (
        "api.config.oidc.audiences[0]=x",
        "api.config.oidc.audiences is required",
    ),
    (
        "api.config.oidc.rolesClaim=roles",
        "api.config.oidc.rolesClaim is required",
    ),
    (
        "api.config.defaults.allowedImageRegistries[0]=ghcr.io",
        "allowedImageRegistries is required",
    ),
    (
        "api.networkPolicy.from[0].podSelector.matchLabels.a=b",
        "api.networkPolicy.from is required",
    ),
];

/// Each on a render of its own.
pub const ALONE: &[Case] = &[
    refused(
        "api.enabled must be a boolean",
        "api.enabled must be true or false",
        &["string:api.enabled=yes"],
    ),
    refused("api must be a map", "api must be a map", &["api=null"]),
    refused(
        "an ipBlock of 0.0.0.0/0 among the API's metrics peers is refused",
        "api.metrics.allowFrom: an ipBlock of 0.0.0.0/0 is every address",
        &[
            "tests/metrics.values.yaml",
            r#"json:api.metrics.allowFrom=[{"ipBlock":{"cidr":"0.0.0.0/0"}}]"#,
        ],
    ),
    renders(
        "the secretref shape renders (a Secret per agent, no policy, no Ingress)",
        &["tests/api-secretref.values.yaml"],
    ),
    renders(
        "api: the shape that sets every value (tests/api-full.values.yaml) renders",
        &["tests/api-full.values.yaml"],
    ),
];

/// Each on a render that is otherwise valid, `tests/api.values.yaml`.
pub const CASES: &[Case] = &[
    // The owner's limit (defaults.maxAgentsPerOwner): the chart sets none, so a deployment of this chart has no limit until it says one.
    omits(
        "api on: the default configuration has no maxAgentsPerOwner (no limit of agents per owner)",
        "maxAgentsPerOwner",
        &[],
    ),
    writes(
        "api on: a deployment's maxAgentsPerOwner is written as given",
        &["maxAgentsPerOwner: 10"],
        &["api.config.defaults.maxAgentsPerOwner=10"],
    ),
    refused(
        "a maxAgentsPerOwner of 0 is refused",
        "maxAgentsPerOwner is a whole number of at least 1",
        &["api.config.defaults.maxAgentsPerOwner=0"],
    ),
    refused(
        "a maxAgentsPerOwner that is not a number is refused",
        "maxAgentsPerOwner is a whole number of at least 1",
        &["string:api.config.defaults.maxAgentsPerOwner=ten"],
    ),
    refused(
        "an issuer that is not an http(s) URL is refused",
        "api.config.oidc.issuer is required",
        &["api.config.oidc.issuer=keycloak.example.com"],
    ),
    refused(
        "an issuer with credentials is refused",
        "api.config.oidc.issuer is required",
        &["api.config.oidc.issuer=https://u:p@keycloak.example.com/realms/x"],
    ),
    refused(
        "no audience is refused",
        "api.config.oidc.audiences is required",
        &["api.config.oidc.audiences=null"],
    ),
    refused(
        "an empty audience list is refused",
        "api.config.oidc.audiences is required",
        &["json:api.config.oidc.audiences=[]"],
    ),
    refused(
        "a blank audience is refused",
        "every audience must be a text that is not blank",
        &[r#"json:api.config.oidc.audiences=["x","  "]"#],
    ),
    refused(
        "no roles claim is refused",
        "api.config.oidc.rolesClaim is required",
        &["api.config.oidc.rolesClaim=null"],
    ),
    refused(
        "a blank roles claim is refused",
        "api.config.oidc.rolesClaim is required",
        &["string:api.config.oidc.rolesClaim= "],
    ),
    refused(
        "a jwksUrl that is not a URL is refused",
        "api.config.oidc.jwksUrl must be an http(s) URL",
        &["api.config.oidc.jwksUrl=keys"],
    ),
    refused(
        "an oidc key that is not a setting is refused (a typo would leave a default in its place)",
        "api.config.oidc.rolesClam is not a setting",
        &["api.config.oidc.rolesClam=x"],
    ),
    refused(
        "a key of api.config that is not oidc, cors or defaults is refused (listen is api.port)",
        "api.config.listen is not a setting of the chart",
        &["api.config.listen=0.0.0.0:9"],
    ),
    omits(
        "api on: no auth section unless the values say one (DPoP is off)",
        "publicOrigins",
        &[],
    ),
    writes(
        "api on: auth.dpop is written into the API's file as given",
        &["publicOrigins:"],
        &[r#"json:api.config.auth.dpop.publicOrigins=["https://api.example.com"]"#],
    ),
    refused(
        "an auth key that is not dpop is refused",
        "api.config.auth.jwt is not a setting",
        &["api.config.auth.jwt=x"],
    ),
    refused(
        "a dpop block with no public origin is refused",
        "publicOrigins is required",
        &["api.config.auth.dpop.maxAgeSeconds=60"],
    ),
    refused(
        "a dpop origin with a path is refused",
        "is not an origin",
        &[r#"json:api.config.auth.dpop.publicOrigins=["https://a.example.com/v1"]"#],
    ),
    refused(
        "a dpop proof age of 0 is refused",
        "maxAgeSeconds is 1 to 600",
        &[
            r#"json:api.config.auth.dpop={"publicOrigins":["https://a.example.com"],"maxAgeSeconds":0}"#,
        ],
    ),
    refused(
        "a dpop future skew above 60 is refused",
        "futureSkewSeconds is 0 to 60",
        &[
            r#"json:api.config.auth.dpop={"publicOrigins":["https://a.example.com"],"futureSkewSeconds":61}"#,
        ],
    ),
    refused(
        "a cors wildcard is refused",
        "a wildcard is refused",
        &[r#"json:api.config.cors.allowedOrigins=["*"]"#],
    ),
    refused(
        "a cors wildcard inside an origin is refused",
        "a wildcard is refused",
        &[r#"json:api.config.cors.allowedOrigins=["https://*.example.com"]"#],
    ),
    refused(
        "a cors origin null is refused",
        "is refused: it is the origin of any sandboxed page",
        &[r#"json:api.config.cors.allowedOrigins=["null"]"#],
    ),
    refused(
        "a cors origin with a trailing slash is refused",
        "is not an origin",
        &[r#"json:api.config.cors.allowedOrigins=["https://a.example.com/"]"#],
    ),
    refused(
        "a cors origin with a path is refused",
        "is not an origin",
        &[r#"json:api.config.cors.allowedOrigins=["https://a.example.com/app"]"#],
    ),
    refused(
        "a cors origin in upper case is refused",
        "is not an origin",
        &[r#"json:api.config.cors.allowedOrigins=["HTTPS://a.example.com"]"#],
    ),
    refused(
        "a cors origin that is not a string is refused",
        "is not an origin",
        &["json:api.config.cors.allowedOrigins=[1]"],
    ),
    refused(
        "a cors origin with the default port of its scheme is refused",
        "names the default port of its scheme",
        &[r#"json:api.config.cors.allowedOrigins=["https://a.example.com:443"]"#],
    ),
    refused(
        "a cors key that is not allowedOrigins is refused",
        "api.config.cors.origins is not a setting",
        &[r#"json:api.config.cors.origins=["https://a.example.com"]"#],
    ),
    refused(
        "no allowedImageRegistries is refused (the binary does not start without it)",
        "allowedImageRegistries is required",
        &["api.config.defaults.allowedImageRegistries=null"],
    ),
    refused(
        "an empty allowedImageRegistries is refused",
        "allowedImageRegistries is required",
        &["json:api.config.defaults.allowedImageRegistries=[]"],
    ),
    refused(
        "an allowedImageRegistries entry that is not a registry host is refused",
        "is not a registry host",
        &[r#"json:api.config.defaults.allowedImageRegistries=["ghcr.io/vymalo"]"#],
    ),
    refused(
        "a store with both cnpg and secretRef is refused",
        "exactly one of cnpg, secretRef, sharedPostgres and cnpgRef",
        &[
            "api.config.defaults.store.secretRef.name=x",
            "api.config.defaults.store.secretRef.key=k",
        ],
    ),
    refused(
        "a store with neither is refused",
        "exactly one of cnpg, secretRef, sharedPostgres and cnpgRef",
        &["api.config.defaults.store.cnpg=null"],
    ),
    // `store.cnpgRef` (AD-092): a Cluster someone else made. Without `database` the operator makes each agent's database, which needs
    // `storeCnpgDatabases`; with it, the Database and the Secret key of its connection string are both named, each with {name}.
    renders(
        "a cnpgRef store that makes the database renders with storeCnpgDatabases",
        &[
            "storeCnpgDatabases=true",
            r#"json:api.config.defaults.store={"cnpg":null,"cnpgRef":{"cluster":"pg"}}"#,
        ],
    ),
    renders(
        "a cnpgRef store with a given database renders",
        &[
            r#"json:api.config.defaults.store={"cnpg":null,"cnpgRef":{"cluster":"pg","database":"{name}","secretRef":{"name":"{name}-owner","key":"uri"}}}"#,
        ],
    ),
    refused(
        "a cnpgRef store that makes the database is refused without storeCnpgDatabases",
        "cnpgRef without database needs storeCnpgDatabases: true",
        &[r#"json:api.config.defaults.store={"cnpg":null,"cnpgRef":{"cluster":"pg"}}"#],
    ),
    refused(
        "a cnpgRef store without a cluster is refused",
        "store.cnpgRef must be a map with cluster",
        &[
            "storeCnpgDatabases=true",
            r#"json:api.config.defaults.store={"cnpg":null,"cnpgRef":{}}"#,
        ],
    ),
    refused(
        "a cnpgRef database without its secretRef is refused",
        "secretRef is required with database, and only then",
        &[
            r#"json:api.config.defaults.store={"cnpg":null,"cnpgRef":{"cluster":"pg","database":"{name}"}}"#,
        ],
    ),
    refused(
        "a cnpgRef secretRef without its database is refused",
        "secretRef is required with database, and only then",
        &[
            "storeCnpgDatabases=true",
            r#"json:api.config.defaults.store={"cnpg":null,"cnpgRef":{"cluster":"pg","secretRef":{"name":"{name}-owner","key":"uri"}}}"#,
        ],
    ),
    refused(
        "a cnpgRef database that every agent would share is refused",
        "cnpgRef.database must hold {name}",
        &[
            r#"json:api.config.defaults.store={"cnpg":null,"cnpgRef":{"cluster":"pg","database":"orders","secretRef":{"name":"{name}-owner","key":"uri"}}}"#,
        ],
    ),
    refused(
        "a cnpgRef secretRef that every agent would share is refused",
        "cnpgRef.secretRef must be a map with name (holding {name}) and key",
        &[
            r#"json:api.config.defaults.store={"cnpg":null,"cnpgRef":{"cluster":"pg","database":"{name}","secretRef":{"name":"owner","key":"uri"}}}"#,
        ],
    ),
    refused(
        "a cnpgRef setting that does not exist is refused",
        "cnpgRef.databse is not a setting",
        &[
            "storeCnpgDatabases=true",
            r#"json:api.config.defaults.store={"cnpg":null,"cnpgRef":{"cluster":"pg","databse":"x"}}"#,
        ],
    ),
    refused(
        "a cnpgRef store is refused while storeCnpg is off",
        "cnpgRef needs storeCnpg",
        &[
            "storeCnpg=false",
            r#"json:api.config.defaults.store={"cnpg":null,"cnpgRef":{"cluster":"pg"}}"#,
        ],
    ),
    refused(
        "no a2aBearer is refused",
        "api.config.defaults.a2aBearer.name and .key are required",
        &["api.config.defaults.a2aBearer=null"],
    ),
    refused(
        "a defaults.namespace that is not the operator's is refused (watchNamespace/watchNamespaces set both)",
        "but the operator watches",
        &["api.config.defaults.namespace=elsewhere"],
    ),
    refused(
        "an image tag that is empty is refused",
        "api.image.tag is required",
        &["api.image.tag="],
    ),
    refused(
        "an image tag latest is refused",
        "api.image.tag must not be latest",
        &["api.image.tag=latest"],
    ),
    refused(
        "a malformed image digest is refused",
        "api.image.digest must be sha256",
        &["api.image.digest=abc"],
    ),
    refused(
        "an empty image repository is refused",
        "api.image.repository is required",
        &["api.image.repository="],
    ),
    refused(
        "zero replicas is refused",
        "api.replicas must be a whole number of at least 1",
        &["api.replicas=0"],
    ),
    refused(
        "a port that is not a port is refused",
        "api.port: 70000 is not a port number",
        &["api.port=70000"],
    ),
    refused(
        "a health port that is not a port is refused",
        "api.healthPort: 0 is not a port number",
        &["api.healthPort=0"],
    ),
    refused(
        "the same port for the API and its health is refused",
        "api.port and api.healthPort must differ",
        &["api.healthPort=8080"],
    ),
    refused(
        "a negative preStop sleep is refused",
        "api.preStopSleepSeconds must be a whole number",
        &["api.preStopSleepSeconds=-1"],
    ),
    refused(
        "a grace period that cannot hold the sleep and the drain is refused",
        "api.terminationGracePeriodSeconds must be a whole number of at least",
        &["api.terminationGracePeriodSeconds=34"],
    ),
    refused(
        "a grace period of sleep + 31 is refused (25 s of drain, 2 s for the health port and 5 s of margin make 32)",
        "api.terminationGracePeriodSeconds must be a whole number of at least api.preStopSleepSeconds + 32",
        &["api.terminationGracePeriodSeconds=36"],
    ),
    renders(
        "a grace period of sleep + 32 renders",
        &["api.terminationGracePeriodSeconds=37"],
    ),
    renders(
        "with no sleep a grace period of 32 renders",
        &[
            "api.preStopSleepSeconds=0",
            "api.terminationGracePeriodSeconds=32",
        ],
    ),
    refused(
        "with no sleep a grace period of 31 is refused",
        "api.terminationGracePeriodSeconds must be a whole number",
        &[
            "api.preStopSleepSeconds=0",
            "api.terminationGracePeriodSeconds=31",
        ],
    ),
    refused(
        "the grace period must grow with the sleep",
        "api.terminationGracePeriodSeconds must be a whole number of at least",
        &["api.preStopSleepSeconds=20"],
    ),
    refused(
        "a service account to use but no name is refused",
        "api.serviceAccount.name is required",
        &["api.serviceAccount.create=false"],
    ),
    refused(
        "an Ingress with no host is refused",
        "api.ingress.host is required",
        &["api.ingress.host="],
    ),
    refused(
        "an Ingress path that does not start with / is refused",
        "api.ingress.path must start with /",
        &["api.ingress.path=v1"],
    ),
    refused(
        "an Ingress pathType that is not one is refused",
        "api.ingress.pathType must be",
        &["api.ingress.pathType=Regex"],
    ),
    // A null (or a text) where a template reads a field is a named refusal, not a nil pointer from a template.
    refused(
        "podLabels: app.kubernetes.io/name (a selector label of the API's pods) is refused",
        "api.podLabels: app.kubernetes.io/name is a selector label",
        &[r#"json:api.podLabels={"app.kubernetes.io/name":"other"}"#],
    ),
    refused(
        "podLabels: app.kubernetes.io/instance is refused",
        "api.podLabels: app.kubernetes.io/instance is a selector label",
        &[r#"json:api.podLabels={"app.kubernetes.io/instance":"other"}"#],
    ),
    refused(
        "podLabels: app.kubernetes.io/component is refused",
        "api.podLabels: app.kubernetes.io/component is a selector label",
        &[r#"json:api.podLabels={"app.kubernetes.io/component":"other"}"#],
    ),
    refused(
        "podAnnotations: checksum/config (the chart's hash of the file) is refused",
        "api.podAnnotations: checksum/config is the chart",
        &[r#"json:api.podAnnotations={"checksum/config":"x"}"#],
    ),
    renders(
        "podLabels and podAnnotations of other names render",
        &[
            r#"json:api.podLabels={"team":"platform"}"#,
            r#"json:api.podAnnotations={"example.com/x":"y"}"#,
        ],
    ),
    refused(
        "api.networkPolicy: null is refused by name",
        "api.networkPolicy must be a map",
        &["api.networkPolicy=null"],
    ),
    refused(
        "api.ingress: null is refused by name",
        "api.ingress must be a map",
        &["api.ingress=null"],
    ),
    refused(
        "api.image: null is refused by name",
        "api.image must be a map",
        &["api.image=null"],
    ),
    refused(
        "api.serviceAccount: null is refused by name",
        "api.serviceAccount must be a map",
        &["api.serviceAccount=null"],
    ),
    refused(
        "api.ingress.tls: null is refused by name while the Ingress is on",
        "api.ingress.tls must be a map",
        &["api.ingress.tls=null"],
    ),
    refused(
        "api.networkPolicy.apiServer: null is refused by name while the policy is on",
        "api.networkPolicy.apiServer must be a map",
        &["api.networkPolicy.apiServer=null"],
    ),
    refused(
        "api.networkPolicy.dns: null is refused by name while the policy is on",
        "api.networkPolicy.dns must be a map",
        &["api.networkPolicy.dns=null"],
    ),
    refused(
        "api.networkPolicy.issuer: null is refused by name while the policy is on",
        "api.networkPolicy.issuer must be a map",
        &["api.networkPolicy.issuer=null"],
    ),
    renders(
        "with the Ingress off, api.ingress.tls: null is not read",
        &["api.ingress.enabled=false", "api.ingress.tls=null"],
    ),
    renders(
        "api.resources: null still renders (a way to ask for no requests and no limits)",
        &["api.resources=null"],
    ),
    refused(
        "no peer that may reach the API is refused while the policy is on",
        "api.networkPolicy.from is required",
        &["api.networkPolicy.from=null"],
    ),
    refused(
        "a peer that names nothing is refused",
        "a peer needs a namespaceSelector",
        &[r#"json:api.networkPolicy.from=[{"foo":"bar"}]"#],
    ),
    refused(
        "a DNS peer that names nothing is refused",
        "api.networkPolicy.dns.to: a peer needs",
        &[r#"json:api.networkPolicy.dns.to=[{"foo":"bar"}]"#],
    ),
    refused(
        "no API server port is refused",
        "api.networkPolicy.apiServer.ports must name at least one port",
        &["api.networkPolicy.apiServer.ports=null"],
    ),
    refused(
        "an issuer peer that names nothing is refused",
        "api.networkPolicy.issuer.to: a peer needs",
        &[r#"json:api.networkPolicy.issuer.to=[{"foo":"bar"}]"#],
    ),
    // ANR-1339: the API's five peer lists go through the same helper as every other peer list's (a list, never a map; a peer that says
    // who; an ipBlock of every address refused).
    refused(
        "an ipBlock of 0.0.0.0/0 among the API's ingress peers is refused",
        "api.networkPolicy.from: an ipBlock of 0.0.0.0/0 is every address",
        &[r#"json:api.networkPolicy.from=[{"ipBlock":{"cidr":"0.0.0.0/0"}}]"#],
    ),
    refused(
        "an ipBlock of 0.0.0.0/0 among the API's DNS peers is refused",
        "api.networkPolicy.dns.to: an ipBlock of 0.0.0.0/0 is every address",
        &[r#"json:api.networkPolicy.dns.to=[{"ipBlock":{"cidr":"0.0.0.0/0"}}]"#],
    ),
    refused(
        "an ipBlock of 0.0.0.0/0 among the issuer's peers is refused",
        "api.networkPolicy.issuer.to: an ipBlock of 0.0.0.0/0 is every address",
        &[r#"json:api.networkPolicy.issuer.to=[{"ipBlock":{"cidr":"0.0.0.0/0"}}]"#],
    ),
    refused(
        "an ipBlock of 0.0.0.0/0 among the dashboard's default peers is refused",
        "api.config.defaults.allowFrom: an ipBlock of 0.0.0.0/0 is every address",
        &[r#"json:api.config.defaults.allowFrom=[{"ipBlock":{"cidr":"0.0.0.0/0"}}]"#],
    ),
    refused(
        "the API's ingress peers as a map are refused (a peer list is a list)",
        "api.networkPolicy.from must be a list of NetworkPolicy peers",
        &[r#"json:api.networkPolicy.from={"namespaceSelector":{}}"#],
    ),
    renders(
        "the API's five peer lists with a real ipBlock each render",
        &[
            r#"json:api.networkPolicy.from=[{"ipBlock":{"cidr":"10.0.0.0/8"}}]"#,
            r#"json:api.networkPolicy.dns.to=[{"ipBlock":{"cidr":"10.0.0.0/8"}}]"#,
            r#"json:api.networkPolicy.issuer.to=[{"ipBlock":{"cidr":"10.0.0.0/8"}}]"#,
            r#"json:api.metrics.allowFrom=[{"ipBlock":{"cidr":"10.0.0.0/8"}}]"#,
            r#"json:api.config.defaults.allowFrom=[{"ipBlock":{"cidr":"10.0.0.0/8"}}]"#,
        ],
    ),
    // api.extraEnv, api.extraVolumes and api.extraVolumeMounts: the chart's own names and paths are not for sale.
    refused(
        "extraEnv: RUST_LOG is refused (the binary reads no such variable since ANR-970)",
        "api.extraEnv: RUST_LOG is read by nothing",
        &[r#"json:api.extraEnv=[{"name":"RUST_LOG","value":"debug"}]"#],
    ),
    refused(
        "extraEnv: API_CONFIG_FILE is refused (--config is the mounted file)",
        "api.extraEnv: API_CONFIG_FILE is read by nothing",
        &[r#"json:api.extraEnv=[{"name":"API_CONFIG_FILE","value":"/x"}]"#],
    ),
    refused(
        "extraEnv: API_LISTEN_ADDR is refused (the file's listen is api.port, which the probes and the Service follow)",
        "api.extraEnv: API_LISTEN_ADDR is read by nothing",
        &[r#"json:api.extraEnv=[{"name":"API_LISTEN_ADDR","value":"0.0.0.0:1"}]"#],
    ),
    refused(
        "extraEnv: HEALTH_ADDR is refused",
        "api.extraEnv: HEALTH_ADDR is read by nothing",
        &[r#"json:api.extraEnv=[{"name":"HEALTH_ADDR","value":"0.0.0.0:1"}]"#],
    ),
    refused(
        "extraEnv: a name set twice is refused",
        "api.extraEnv: A is set twice",
        &[r#"json:api.extraEnv=[{"name":"A","value":"1"},{"name":"A","value":"2"}]"#],
    ),
    refused(
        "extraEnv: an entry with no name is refused",
        "api.extraEnv: every entry is a map with a name",
        &[r#"json:api.extraEnv=[{"value":"1"}]"#],
    ),
    refused(
        "extraEnv: an entry that is not a map is refused",
        "api.extraEnv: every entry is a map with a name",
        &[r#"json:api.extraEnv=["A=1"]"#],
    ),
    refused(
        "extraEnv: a name that is not a variable name is refused",
        "is not an environment variable name",
        &[r#"json:api.extraEnv=[{"name":"A B","value":"1"}]"#],
    ),
    refused(
        "extraEnv: a value that is not a list is refused",
        "api.extraEnv must be a list",
        &["api.extraEnv=x"],
    ),
    refused(
        "extraVolumes: a volume named config (the chart's) is refused",
        "api.extraVolumes: `config` is the chart",
        &[r#"json:api.extraVolumes=[{"name":"config","emptyDir":{}}]"#],
    ),
    refused(
        "extraVolumes: a name used twice is refused",
        "api.extraVolumes: ca is named twice",
        &[r#"json:api.extraVolumes=[{"name":"ca","emptyDir":{}},{"name":"ca","emptyDir":{}}]"#],
    ),
    refused(
        "extraVolumeMounts: a mount of a volume that is not in extraVolumes is refused",
        "api.extraVolumeMounts: nothing is not a volume of api.extraVolumes",
        &[r#"json:api.extraVolumeMounts=[{"name":"nothing","mountPath":"/x"}]"#],
    ),
    refused(
        "extraVolumeMounts: a mount at the configuration directory is refused",
        "which is the configuration file",
        &[
            CA_VOLUME,
            r#"json:api.extraVolumeMounts=[{"name":"ca","mountPath":"/etc/aap-api"}]"#,
        ],
    ),
    refused(
        "extraVolumeMounts: a mount under the configuration directory is refused",
        "which is the configuration file",
        &[
            CA_VOLUME,
            r#"json:api.extraVolumeMounts=[{"name":"ca","mountPath":"/etc/aap-api/ca"}]"#,
        ],
    ),
    refused(
        "extraVolumeMounts: a mount at the configuration file is refused",
        "which is the configuration file",
        &[
            CA_VOLUME,
            r#"json:api.extraVolumeMounts=[{"name":"ca","mountPath":"/etc/aap-api/config.yaml"}]"#,
        ],
    ),
    refused(
        "extraVolumeMounts: a mount at the configuration directory with a trailing slash is refused",
        "which is the configuration file",
        &[
            CA_VOLUME,
            r#"json:api.extraVolumeMounts=[{"name":"ca","mountPath":"/etc/aap-api/"}]"#,
        ],
    ),
    refused(
        "extraVolumeMounts: a relative mount path is refused",
        "must be an absolute path",
        &[
            CA_VOLUME,
            r#"json:api.extraVolumeMounts=[{"name":"ca","mountPath":"etc/ca"}]"#,
        ],
    ),
    renders(
        "extraVolumeMounts: /etc/aap-api-ca, which only starts like the configuration directory, renders",
        &[
            CA_VOLUME,
            r#"json:api.extraVolumeMounts=[{"name":"ca","mountPath":"/etc/aap-api-ca"}]"#,
        ],
    ),
    renders(
        "extraEnv with a secretKeyRef (a proxy URL with credentials) renders: the pod reads that Secret, the API's Role does not",
        &[
            r#"json:api.extraEnv=[{"name":"HTTPS_PROXY","valueFrom":{"secretKeyRef":{"name":"proxy","key":"url"}}}]"#,
        ],
    ),
    refused(
        "an issuer port that is not a port is refused",
        "api.networkPolicy.issuer.ports: 99999 is not a port number",
        &["json:api.networkPolicy.issuer.ports=[99999]"],
    ),
    // The URL, the origins and the registries are read as the binary reads them (aap-auth-oidc's http_url, aap-platform-api's CorsOrigins,
    // aap-forms' is_host): a value the binary refuses at start is refused here, by name, and the edge of what it accepts renders.
    refused(
        "an issuer with a query is refused (the binary compares it with the iss of a token)",
        "api.config.oidc.issuer is required",
        &["api.config.oidc.issuer=https://keycloak.example.com/realms/x?a=1"],
    ),
    refused(
        "an issuer with a fragment is refused",
        "api.config.oidc.issuer is required",
        &["api.config.oidc.issuer=https://keycloak.example.com/realms/x#f"],
    ),
    refused(
        "an issuer with a query and no path is refused",
        "api.config.oidc.issuer is required",
        &["api.config.oidc.issuer=https://keycloak.example.com?a=1"],
    ),
    refused(
        "an issuer with a port above 65535 is refused",
        "api.config.oidc.issuer is required",
        &["api.config.oidc.issuer=https://keycloak.example.com:70000/realms/x"],
    ),
    refused(
        "an issuer with port 0 is refused",
        "api.config.oidc.issuer is required",
        &["api.config.oidc.issuer=https://keycloak.example.com:0/realms/x"],
    ),
    refused(
        "an issuer with a port that is not a number is refused",
        "api.config.oidc.issuer is required",
        &["api.config.oidc.issuer=https://keycloak.example.com:https/realms/x"],
    ),
    renders(
        "an issuer with a port renders",
        &["api.config.oidc.issuer=https://keycloak.example.com:8443/realms/x"],
    ),
    renders(
        "an issuer that is an IPv6 literal with a port renders",
        &["api.config.oidc.issuer=http://[::1]:8080/realms/x"],
    ),
    refused(
        "a jwksUrl with a port above 65535 is refused",
        "api.config.oidc.jwksUrl must be an http(s) URL",
        &["api.config.oidc.jwksUrl=https://keycloak.example.com:99999/certs"],
    ),
    refused(
        "a jwksUrl with credentials is refused",
        "api.config.oidc.jwksUrl must be an http(s) URL",
        &["api.config.oidc.jwksUrl=https://u:p@keycloak.example.com/certs"],
    ),
    renders(
        "a jwksUrl may have a query (the binary only asks for a host and no credentials)",
        &["api.config.oidc.jwksUrl=https://keycloak.example.com/certs?a=1"],
    ),
    refused(
        "a registry with a trailing dot is refused (aap-forms' is_host: an empty label)",
        "is not a registry host",
        &[r#"json:api.config.defaults.allowedImageRegistries=["ghcr.io."]"#],
    ),
    refused(
        "a registry with an empty label is refused",
        "is not a registry host",
        &[r#"json:api.config.defaults.allowedImageRegistries=["a..b"]"#],
    ),
    refused(
        "a registry whose label starts with - is refused",
        "is not a registry host",
        &[r#"json:api.config.defaults.allowedImageRegistries=["-a.io"]"#],
    ),
    refused(
        "a registry whose label ends with - is refused",
        "is not a registry host",
        &[r#"json:api.config.defaults.allowedImageRegistries=["a-.io"]"#],
    ),
    refused(
        "a registry with an empty port is refused",
        "is not a registry host",
        &[r#"json:api.config.defaults.allowedImageRegistries=["a.io:"]"#],
    ),
    refused(
        "a registry with an underscore is refused",
        "is not a registry host",
        &[r#"json:api.config.defaults.allowedImageRegistries=["a_b.io"]"#],
    ),
    renders(
        "registries as the binary reads them (a port, one label, upper case, a hyphen inside a label) render",
        &[
            r#"json:api.config.defaults.allowedImageRegistries=["registry.example:5000","localhost:5000","x","GHCR.io","a-b.c-d.io"]"#,
        ],
    ),
    refused(
        "an origin with a port above 65535 is refused",
        "is not an origin",
        &[r#"json:api.config.cors.allowedOrigins=["https://a.example.com:99999"]"#],
    ),
    refused(
        "an origin with port 0 is refused",
        "is not an origin",
        &[r#"json:api.config.cors.allowedOrigins=["https://a.example.com:0"]"#],
    ),
    refused(
        "an origin with a leading zero in the port is refused",
        "is not an origin",
        &[r#"json:api.config.cors.allowedOrigins=["https://a.example.com:08080"]"#],
    ),
    refused(
        "an origin with an empty port is refused",
        "is not an origin",
        &[r#"json:api.config.cors.allowedOrigins=["https://a.example.com:"]"#],
    ),
    refused(
        "an origin whose host has an underscore is refused",
        "is not an origin",
        &[r#"json:api.config.cors.allowedOrigins=["https://a_b.example.com"]"#],
    ),
    refused(
        "an origin whose host has a tilde is refused",
        "is not an origin",
        &[r#"json:api.config.cors.allowedOrigins=["https://a~b.example.com"]"#],
    ),
    refused(
        "an origin with user information is refused",
        "is not an origin",
        &[r#"json:api.config.cors.allowedOrigins=["https://u@a.example.com"]"#],
    ),
    refused(
        "an origin with port 80 on http is refused (the default port of its scheme)",
        "names the default port of its scheme",
        &[r#"json:api.config.cors.allowedOrigins=["http://a.example.com:80"]"#],
    ),
    refused(
        "an origin with port 80 on ws is refused",
        "names the default port of its scheme",
        &[r#"json:api.config.cors.allowedOrigins=["ws://a.example.com:80"]"#],
    ),
    refused(
        "an origin with port 443 on wss is refused",
        "names the default port of its scheme",
        &[r#"json:api.config.cors.allowedOrigins=["wss://a.example.com:443"]"#],
    ),
    refused(
        "an IPv6 origin with the default port of its scheme is refused",
        "names the default port of its scheme",
        &[r#"json:api.config.cors.allowedOrigins=["https://[::1]:443"]"#],
    ),
    renders(
        "origins as a browser writes them (a port, an IPv6 literal, another scheme, 443 on http and 80 on https) render",
        &[
            r#"json:api.config.cors.allowedOrigins=["http://localhost:3000","http://[::1]:8080","tauri://localhost","https://a.example.com:8443","http://a.example.com:443","https://a.example.com:80"]"#,
        ],
    ),
    // The keys of defaults and the store, which the binary refuses at start and the chart can see.
    refused(
        "a key of api.config.defaults that is not a setting is refused (a typo would leave a default in its place)",
        "api.config.defaults.bogus is not a setting of the API",
        &["api.config.defaults.bogus=1"],
    ),
    refused(
        "an offerLabel with a space is refused",
        "api.config.defaults.offerLabel must be a label key with no space",
        &["string:api.config.defaults.offerLabel=not a label"],
    ),
    refused(
        "a defaults.allowFrom peer that names nothing is refused",
        "api.config.defaults.allowFrom: a peer needs",
        &[r#"json:api.config.defaults.allowFrom=[{"foo":"bar"}]"#],
    ),
    refused(
        "store.cnpg.instances 0 is refused",
        "store.cnpg.instances must be a whole number of at least 1",
        &["api.config.defaults.store.cnpg.instances=0"],
    ),
    refused(
        "store.cnpg.instances 1.5 is refused",
        "store.cnpg.instances must be a whole number of at least 1",
        &["api.config.defaults.store.cnpg.instances=1.5"],
    ),
    refused(
        "store.cnpg.storage.size that is not a size is refused",
        "store.cnpg.storage.size must be a size",
        &["api.config.defaults.store.cnpg.storage.size=lots"],
    ),
    refused(
        "store.cnpg.storage.size 0Gi is refused (a size has something in it)",
        "store.cnpg.storage.size must be a size",
        &["api.config.defaults.store.cnpg.storage.size=0Gi"],
    ),
    renders(
        "a size as the binary reads it (20Gi, 0.5Ti, 1e3) renders",
        &["api.config.defaults.store.cnpg.storage.size=0.5Ti"],
    ),
    refused(
        "a secretRef name without {name} is refused (every agent would share one ledger)",
        "store.secretRef.name must hold {name}",
        &[
            "api.config.defaults.store.cnpg=null",
            "api.config.defaults.store.secretRef.name=db",
            "api.config.defaults.store.secretRef.key=k",
        ],
    ),
    renders(
        "with the policy off, no peer is needed",
        &[
            "api.networkPolicy.enabled=false",
            "api.networkPolicy.from=null",
        ],
    ),
];
