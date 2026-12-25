//! What the chart refuses of the Platform API's workload listener (`api.workload`), by name.

use super::cases::{Case, refused, renders};

/// On top of tests/workload.values.yaml.
pub const ON: &[Case] = &[
    renders(
        "api.workload accepts a client with only platform:agents.read.owner (AD-072)",
        &[r#"json:api.workload.clients[0].permissions=["platform:agents.read.owner"]"#],
    ),
    refused(
        "api.workload refuses --set-json api.workload.clients=[]",
        "api.workload.clients is required",
        &["json:api.workload.clients=[]"],
    ),
    refused(
        "api.workload refuses --set api.workload.clients[0].spiffeId=orchestrator",
        "must be the certificate's exact URI SAN",
        &["api.workload.clients[0].spiffeId=orchestrator"],
    ),
    refused(
        "api.workload refuses --set api.workload.clients[0].spiffeId=spiffe://another/ns/x y",
        "must be the certificate's exact URI SAN",
        &["api.workload.clients[0].spiffeId=spiffe://another/ns/x y"],
    ),
    refused(
        "api.workload refuses --set api.workload.clients[1].spiffeId=spiffe://another/ns/another-agents/sa/orchestrator",
        "is named twice",
        &["api.workload.clients[1].spiffeId=spiffe://another/ns/another-agents/sa/orchestrator"],
    ),
    refused(
        "api.workload refuses --set api.workload.clients[0].permissions[0]=platform:agents.read",
        "are grantable this way",
        &["api.workload.clients[0].permissions[0]=platform:agents.read"],
    ),
    refused(
        "api.workload refuses --set api.workload.clients[0].permissions[0]=platform:secrets.pick",
        "are grantable this way",
        &["api.workload.clients[0].permissions[0]=platform:secrets.pick"],
    ),
    refused(
        "api.workload refuses --set api.workload.tls.secretName=",
        "api.workload.tls.secretName is required",
        &["api.workload.tls.secretName="],
    ),
    refused(
        "api.workload refuses --set api.workload.clientCa.configMap=",
        "api.workload.clientCa.configMap is required",
        &["api.workload.clientCa.configMap="],
    ),
    refused(
        "api.workload refuses --set api.workload.clientCa.key=",
        "api.workload.clientCa.key must name",
        &["api.workload.clientCa.key="],
    ),
    refused(
        "api.workload refuses --set api.workload.clientAuth=required",
        "api.workload.clientAuth is not a setting",
        &["api.workload.clientAuth=required"],
    ),
    refused(
        "api.workload refuses --set api.workload.clientAuth=optional",
        "api.workload.clientAuth is not a setting",
        &["api.workload.clientAuth=optional"],
    ),
    refused(
        "api.workload refuses --set api.workload.port=8080",
        "must differ from api.port",
        &["api.workload.port=8080"],
    ),
    refused(
        "api.workload refuses --set api.workload.port=8081",
        "must differ from api.port",
        &["api.workload.port=8081"],
    ),
    refused(
        "api.workload refuses --set api.workload.port=9090",
        "must differ from api.port",
        &["api.workload.port=9090"],
    ),
    refused(
        "api.workload refuses --set api.workload.port=70000",
        "is not a port number",
        &["api.workload.port=70000"],
    ),
    refused(
        "api.workload refuses --set-json api.workload.from=[]",
        "api.workload.from is required while api.networkPolicy.enabled",
        &["json:api.workload.from=[]"],
    ),
    refused(
        r#"api.workload refuses --set-json api.workload.from=[{"cidr":"10.0.0.0/8"}]"#,
        "a peer needs a namespaceSelector",
        &[r#"json:api.workload.from=[{"cidr":"10.0.0.0/8"}]"#],
    ),
    refused(
        "api.workload refuses --set api.workload.tokenSecret=x",
        "is not a setting",
        &["api.workload.tokenSecret=x"],
    ),
    refused(
        "api.workload refuses --set api.workload.handshakeTimeoutSecs=0",
        "api.workload.handshakeTimeoutSecs must be a whole number from 1 to 60",
        &["api.workload.handshakeTimeoutSecs=0"],
    ),
    refused(
        "api.workload refuses --set api.workload.maxHandshakesPerIp=0",
        "api.workload.maxHandshakesPerIp must be a whole number from 1 to 1024",
        &["api.workload.maxHandshakesPerIp=0"],
    ),
    refused(
        "api.workload refuses --set api.workload.maxConnections=70000",
        "api.workload.maxConnections must be a whole number from 1 to 65536",
        &["api.workload.maxConnections=70000"],
    ),
    refused(
        r#"api.workload refuses --set-json api.workload.from=[{"ipBlock":{"cidr":"0.0.0.0/0"}}]"#,
        "api.workload.from: an ipBlock of 0.0.0.0/0 is every address",
        &[r#"json:api.workload.from=[{"ipBlock":{"cidr":"0.0.0.0/0"}}]"#],
    ),
    refused(
        "api.workload refuses --set api.workload.clients[0].password=x",
        "is not a setting: spiffeId or permissions",
        &["api.workload.clients[0].password=x"],
    ),
    refused(
        r#"api.workload refuses --set-json api.extraVolumes=[{"name":"workload-tls","emptyDir":{}}]"#,
        "is the chart's volume of api.workload",
        &[r#"json:api.extraVolumes=[{"name":"workload-tls","emptyDir":{}}]"#],
    ),
    refused(
        "api.workload refuses a mount over its directory",
        "where api.workload mounts",
        &[
            r#"json:api.extraVolumes=[{"name":"x","emptyDir":{}}]"#,
            r#"json:api.extraVolumeMounts=[{"name":"x","mountPath":"/etc/aap-api-workload/more"}]"#,
        ],
    ),
];

/// On top of tests/api.values.yaml.
pub const API_ON: &[Case] = &[refused(
    "api.workload refuses a block that is not a map",
    "api.workload must be a map",
    &["api.workload=yes"],
)];

/// On top of tests/workload-dnssan.values.yaml.
pub const IDENTITY: &[Case] = &[
    refused(
        "api.workload.identity.mode is refused for an unknown value",
        "api.workload.identity.mode must be dnsSan, uriSan or spiffe",
        &["api.workload.identity.mode=bogus"],
    ),
    refused(
        "api.workload.identity.mode dnsSan with a spiffeId is refused (the field is mode-conditional)",
        "api.workload.identity.clients[0].spiffeId in mode dnsSan",
        &["api.workload.identity.clients[0].spiffeId=spiffe://another/ns/agents/sa/orchestrator"],
    ),
    refused(
        "api.workload.identity.mode uriSan with a dnsSan is refused (the field is mode-conditional)",
        "api.workload.identity.clients[0].dnsSan in mode uriSan",
        &[
            "api.workload.identity.mode=uriSan",
            "api.workload.identity.trustDomain=example",
            r#"json:api.workload.identity.clients=[{"dnsSan":"foo.agents.svc","permissions":["platform:agents.own"]}]"#,
        ],
    ),
    refused(
        "api.workload.identity.mode dnsSan with a wrong-shape dnsSan is refused (<sa>.<ns>.svc only)",
        "must be <sa>.<ns>.svc",
        &[
            r#"json:api.workload.identity.clients=[{"dnsSan":"foo.agents","permissions":["platform:agents.own"]}]"#,
        ],
    ),
    refused(
        "api.workload.identity.mode dnsSan with a duplicate dnsSan is refused",
        "is named twice: one identity has one set of permissions",
        &[
            r#"json:api.workload.identity.clients=[{"dnsSan":"a.agents.svc","permissions":["platform:agents.own"]},{"dnsSan":"a.agents.svc","permissions":["platform:agents.own"]}]"#,
        ],
    ),
    refused(
        "api.workload.identity.mode none is refused (the binary has no none; omit the block for off)",
        "api.workload.identity.mode must be dnsSan, uriSan or spiffe",
        &[
            "api.workload.identity.mode=none",
            r#"json:api.workload.identity.clients=[{"dnsSan":"a.agents.svc","permissions":["platform:agents.own"]}]"#,
        ],
    ),
    refused(
        "api.workload.identity.mode uriSan without trustDomain is refused (the SPIFFE id carries it, AD-077 decision 4)",
        "trustDomain is required for mode uriSan",
        &[
            "api.workload.identity.mode=uriSan",
            r#"json:api.workload.identity.clients=[{"spiffeId":"spiffe://another/ns/agents/sa/a","permissions":["platform:agents.own"]}]"#,
        ],
    ),
    refused(
        "api.workload.identity.mode spiffe is refused (mode 3, AD-077, is reserved)",
        "mode 3 (AD-077, SPIRE SVID) is reserved and not built",
        &[
            "api.workload.identity.mode=spiffe",
            "json:api.workload.identity.clients=[]",
        ],
    ),
];

/// The lifetime warning, on top of tests/workload.values.yaml: 0 and a value past a year are mistakes and not "off" (ANR-1374).
pub const LIFETIME: &[Case] = &[
    refused(
        "api.workload: a longest lifetime of 0 is refused (ANR-1374)",
        "api.workload.maxLeafLifetimeSecs must be a whole number from 1 to 31536000",
        &["api.workload.maxLeafLifetimeSecs=0"],
    ),
    refused(
        "api.workload: a longest lifetime of -1 is refused (ANR-1374)",
        "api.workload.maxLeafLifetimeSecs must be a whole number from 1 to 31536000",
        &["api.workload.maxLeafLifetimeSecs=-1"],
    ),
    refused(
        "api.workload: a longest lifetime of 31536001 is refused (ANR-1374)",
        "api.workload.maxLeafLifetimeSecs must be a whole number from 1 to 31536000",
        &["api.workload.maxLeafLifetimeSecs=31536001"],
    ),
    refused(
        "api.workload: a longest lifetime of abc is refused (ANR-1374)",
        "api.workload.maxLeafLifetimeSecs must be a whole number from 1 to 31536000",
        &["string:api.workload.maxLeafLifetimeSecs=abc"],
    ),
];

/// The revocation list, on top of tests/workload.values.yaml.
pub const CRL: &[Case] = &[
    refused(
        "api.workload refuses crlUrl=ftp://openbao/crl",
        "must be an http:// or https:// URL",
        &["api.workload.crlUrl=ftp://openbao/crl"],
    ),
    refused(
        "api.workload refuses crlUrl=https://openbao/crl x",
        "must be an http:// or https:// URL",
        &["api.workload.crlUrl=https://openbao/crl x"],
    ),
    refused(
        "api.workload refuses crlUrl=http://openbao:8200/crl",
        "plain http://",
        &["api.workload.crlUrl=http://openbao:8200/crl"],
    ),
    refused(
        "api.workload refuses crlRefreshSecs=0",
        "crlRefreshSecs must be a whole number from 1 to 86400",
        &[
            "api.workload.crlUrl=https://openbao.example.com/crl",
            "api.workload.crlRefreshSecs=0",
        ],
    ),
    refused(
        "api.workload refuses crlRefreshSecs=86401",
        "crlRefreshSecs must be a whole number from 1 to 86400",
        &[
            "api.workload.crlUrl=https://openbao.example.com/crl",
            "api.workload.crlRefreshSecs=86401",
        ],
    ),
    refused(
        "api.workload refuses crlMaxAgeSecs=59",
        "crlMaxAgeSecs must be a whole number from 60 to 86400",
        &[
            "api.workload.crlUrl=https://openbao.example.com/crl",
            "api.workload.crlMaxAgeSecs=59",
        ],
    ),
    refused(
        "api.workload refuses crlMaxAgeSecs=86401",
        "crlMaxAgeSecs must be a whole number from 60 to 86400",
        &[
            "api.workload.crlUrl=https://openbao.example.com/crl",
            "api.workload.crlMaxAgeSecs=86401",
        ],
    ),
    refused(
        "api.workload refuses a refresh too close to the bound of the revocation list",
        "must leave room for at least two attempts",
        &[
            "api.workload.crlUrl=https://openbao.example.com/crl",
            "api.workload.crlRefreshSecs=100",
            "api.workload.crlMaxAgeSecs=150",
        ],
    ),
    refused(
        "api.workload refuses bounds of a revocation list without a URL",
        "a revocation list has no source",
        &["api.workload.crlRefreshSecs=120"],
    ),
    refused(
        "api.workload refuses a bad peer of the revocation list",
        "a peer needs a namespaceSelector",
        &[
            "api.workload.crlUrl=https://openbao.example.com/crl",
            r#"json:api.workload.crlTo=[{"cidr":"10.0.0.0/8"}]"#,
        ],
    ),
];
