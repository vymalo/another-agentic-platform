//! What the chart refuses of the values of run pods, with the name of the value: the operator would refuse the same at start, and a pod
//! that never starts is the worse way to hear it.

use super::cases::{Case, refused, renders};

/// Each on a render with run pods on and every other value the default.
pub const CASES: &[Case] = &[
    refused(
        "refused: nodeType.labelKey without admitted",
        "runPods.nodeType.labelKey and runPods.nodeType.admitted go together",
        &["runPods.nodeType.labelKey=example.com/node-type"],
    ),
    refused(
        "refused: nodeType.admitted without labelKey",
        "runPods.nodeType.labelKey and runPods.nodeType.admitted go together",
        &["runPods.nodeType.admitted={a}"],
    ),
    refused(
        "refused: a nodeType key that is not a label key",
        "is not a label key",
        &[
            "runPods.nodeType.labelKey=not a key",
            "runPods.nodeType.admitted={a}",
        ],
    ),
    refused(
        "refused: a nodeType value that is not a label value",
        "is not a label value",
        &[
            "runPods.nodeType.labelKey=example.com/node-type",
            "runPods.nodeType.admitted={a b}",
        ],
    ),
    refused(
        "refused: a nodeSelector on the key of nodeType",
        "runPods.nodeSelector.example.com/node-type is the key of runPods.nodeType.labelKey",
        &[
            "runPods.nodeType.labelKey=example.com/node-type",
            "runPods.nodeType.admitted={a}",
            r#"runPods.nodeSelector.example\.com/node-type=a"#,
        ],
    ),
    refused(
        "refused: a required term of nodeAffinity on the key of nodeType",
        "runPods.nodeAffinity: a required term already has a matchExpressions entry on",
        &[
            "runPods.nodeType.labelKey=example.com/node-type",
            "runPods.nodeType.admitted={a}",
            "runPods.nodeAffinity.requiredDuringSchedulingIgnoredDuringExecution.nodeSelectorTerms[0].matchExpressions[0].key=example.com/node-type",
            "runPods.nodeAffinity.requiredDuringSchedulingIgnoredDuringExecution.nodeSelectorTerms[0].matchExpressions[0].operator=Exists",
        ],
    ),
    renders(
        "a required term of nodeAffinity on another key renders with nodeType named",
        &[
            "runPods.nodeType.labelKey=example.com/node-type",
            "runPods.nodeType.admitted={a}",
            "runPods.nodeAffinity.requiredDuringSchedulingIgnoredDuringExecution.nodeSelectorTerms[0].matchExpressions[0].key=kubernetes.io/arch",
            "runPods.nodeAffinity.requiredDuringSchedulingIgnoredDuringExecution.nodeSelectorTerms[0].matchExpressions[0].operator=Exists",
        ],
    ),
    refused(
        "refused: a key of nodeType that is not a setting",
        "runPods.nodeType.bogus is not a setting",
        &["runPods.nodeType.bogus=1"],
    ),
    refused(
        "refused: the repository image prefix 'ghcr.io'",
        "is not an image prefix",
        &["string:runPods.repositoryImages.allowedPrefixes[0]=ghcr.io"],
    ),
    refused(
        "refused: the repository image prefix 'ghcr.io/acme'",
        "is not an image prefix",
        &["string:runPods.repositoryImages.allowedPrefixes[0]=ghcr.io/acme"],
    ),
    refused(
        "refused: the repository image prefix 'ghcr.io/acme/*'",
        "is not an image prefix",
        &["string:runPods.repositoryImages.allowedPrefixes[0]=ghcr.io/acme/*"],
    ),
    refused(
        "refused: the repository image prefix 'ghcr.io/${X}/'",
        "is not an image prefix",
        &["string:runPods.repositoryImages.allowedPrefixes[0]=ghcr.io/${X}/"],
    ),
    refused(
        "refused: the repository image prefix 'ghcr.io/a b/'",
        "is not an image prefix",
        &["string:runPods.repositoryImages.allowedPrefixes[0]=ghcr.io/a b/"],
    ),
    refused(
        "refused: the repository image prefix 'ghcr.io/a'b/'",
        "is not an image prefix",
        &["string:runPods.repositoryImages.allowedPrefixes[0]=ghcr.io/a'b/"],
    ),
    refused(
        "refused: the repository image prefix '/'",
        "is not an image prefix",
        &["string:runPods.repositoryImages.allowedPrefixes[0]=/"],
    ),
    refused(
        "refused: the repository image prefix ':'",
        "is not an image prefix",
        &["string:runPods.repositoryImages.allowedPrefixes[0]=:"],
    ),
    refused(
        "refused: the repository image prefix '-a/'",
        "is not an image prefix",
        &["string:runPods.repositoryImages.allowedPrefixes[0]=-a/"],
    ),
    refused(
        "refused: a repository image prefix that is not a string",
        "is not an image prefix",
        &["runPods.repositoryImages.allowedPrefixes[0]=5"],
    ),
    refused(
        "refused: repositoryImages.allowedPrefixes that is not a list",
        "must be a list of image prefixes",
        &["runPods.repositoryImages.allowedPrefixes=ghcr.io/acme/"],
    ),
    refused(
        "refused: seventeen repository image prefixes",
        "at most 16",
        &[
            "runPods.repositoryImages.allowedPrefixes={a/,b/,c/,d/,e/,f/,g/,h/,i/,j/,k/,l/,m/,n/,o/,p/,q/}",
        ],
    ),
    refused(
        "refused: a key of repositoryImages that is not a setting",
        "runPods.repositoryImages.bogus is not a setting",
        &["runPods.repositoryImages.bogus=1"],
    ),
    renders(
        "sixteen repository image prefixes render",
        &[
            "runPods.repositoryImages.allowedPrefixes={a/,b/,c/,d/,e/,f/,g/,h/,i/,j/,k/,l/,m/,n/,o/,p/}",
        ],
    ),
    refused(
        "refused: a size class with no CPU request (ANR-660)",
        "runPodClasses.standard.requests.cpu is required",
        &["runPodClasses.standard.requests.cpu=null"],
    ),
    refused(
        "refused: a size class with no memory request (ANR-660)",
        "runPodClasses.standard.requests.memory is required",
        &["runPodClasses.standard.requests.memory=null"],
    ),
    refused(
        "refused: a run class that is not the name of a RuntimeClass",
        "runPods.runtimeClassName must be the name of a RuntimeClass",
        &["runPods.runtimeClassName=Not A Class"],
    ),
    refused(
        "refused: a size class's runtimeClassName that is not the name of a RuntimeClass",
        r#"runPodClasses.large.runtimeClassName: "Not A Class" is not the name of a RuntimeClass"#,
        &[
            "runPodClasses.large.runtimeClassName=Not A Class",
            "runPodClasses.large.limits.memory=1Gi",
            "runPodClasses.large.limits.cpu=1",
            "runPodClasses.large.limits.ephemeral-storage=1Gi",
            "runPodClasses.large.requests.ephemeral-storage=1Gi",
        ],
    ),
    refused(
        "refused: a size class's runtimeClassName that is not a string",
        "runPodClasses.large.runtimeClassName must be a string",
        &[
            "runPodClasses.large.runtimeClassName=7",
            "runPodClasses.large.limits.memory=1Gi",
            "runPodClasses.large.limits.cpu=1",
            "runPodClasses.large.limits.ephemeral-storage=1Gi",
            "runPodClasses.large.requests.ephemeral-storage=1Gi",
        ],
    ),
    refused(
        "refused: run pods on with no size class",
        "runPodClasses must name at least one size class",
        &["runPodClasses.standard=null"],
    ),
    refused(
        "refused: a size class with no memory limit",
        "runPodClasses.standard.limits.memory is required",
        &["runPodClasses.standard.limits=null"],
    ),
    // AD-061: the CPU and ephemeral-storage limits the admission policy requires of every container are required of a class at render.
    refused(
        "refused: a size class with no CPU limit (AD-061)",
        "runPodClasses.standard.limits.cpu is required",
        &["runPodClasses.standard.limits.cpu=null"],
    ),
    refused(
        "refused: a size class with no ephemeral-storage limit (AD-061)",
        "runPodClasses.standard.limits.ephemeral-storage is required",
        &["runPodClasses.standard.limits.ephemeral-storage=null"],
    ),
    refused(
        "refused: a size class with no ephemeral-storage request (AD-061)",
        "runPodClasses.standard.requests.ephemeral-storage is required",
        &["runPodClasses.standard.requests.ephemeral-storage=null"],
    ),
    refused(
        "refused: a size class named as no DNS label",
        "the name of a class is a DNS label",
        &["runPodClasses.Big_One.limits.memory=1Gi"],
    ),
    refused(
        "refused: a size class resource that is not a quantity",
        "is not a quantity",
        &["runPodClasses.standard.limits.memory=lots"],
    ),
    refused(
        "refused: a key of a size class that is not requests or limits",
        "is not a setting: requests, limits or runtimeClassName",
        &["runPodClasses.standard.cpu=1"],
    ),
    refused(
        "refused: a run image with no digest",
        "runPods.image.digest must be sha256:",
        &["runPods.image.digest="],
    ),
    refused(
        "refused: a run image whose digest is not one",
        "runPods.image.digest must be sha256:",
        &["runPods.image.digest=sha256:abc"],
    ),
    refused(
        "refused: a run image tagged latest",
        "runPods.image.tag must not be latest",
        &["runPods.image.tag=latest"],
    ),
    refused(
        "refused: a run image with no repository",
        "runPods.image.repository is required",
        &["runPods.image.repository="],
    ),
    refused(
        "refused: a pull policy that is not one",
        "runPods.image.pullPolicy must be",
        &["runPods.image.pullPolicy=Sometimes"],
    ),
    refused(
        "refused: a quota of no pod",
        "runPods.quota.pods must be a whole number of at least 1",
        &["runPods.quota.pods=0"],
    ),
    refused(
        "refused: a quota of a fraction of a pod",
        "runPods.quota.pods must be a whole number of at least 1",
        &["runPods.quota.pods=1.5"],
    ),
    refused(
        "refused: a memory quota that is not a quantity",
        "runPods.quota.limitsMemory must be a quantity above zero",
        &["runPods.quota.limitsMemory=lots"],
    ),
    refused(
        "refused: a memory quota of zero",
        "runPods.quota.limitsMemory must be a quantity above zero",
        &["runPods.quota.limitsMemory=0"],
    ),
    refused(
        "refused: a key of runPods the operator does not read",
        "runPods.bogus is not a setting",
        &["runPods.bogus=1"],
    ),
    refused(
        "refused: a key of the quota the operator does not read",
        "runPods.quota.bogus is not a setting",
        &["runPods.quota.bogus=1"],
    ),
    refused(
        "refused: a key of the image the operator does not read",
        "runPods.image.bogus is not a setting",
        &["runPods.image.bogus=1"],
    ),
    refused(
        "refused: a key of the network policy the operator does not read",
        "runPods.networkPolicy.bogus is not a setting",
        &["runPods.networkPolicy.bogus=1"],
    ),
    refused(
        "refused: a block that is null",
        "runPods.quota must be a map",
        &["runPods.quota=null"],
    ),
    refused(
        "refused: a container name that is none",
        "runPods.container must be a container name",
        &["runPods.container=Run_Container"],
    ),
    refused(
        "refused: a negative idle time",
        "runPods.idleSecs must be a whole number, 0 or more",
        &["runPods.idleSecs=-1"],
    ),
    refused(
        "refused: no time to be ready",
        "runPods.readyTimeoutSecs must be a whole number, 1 or more",
        &["runPods.readyTimeoutSecs=0"],
    ),
    refused(
        "refused: the model key in a run pod, which holds none (adam-rs ADR 0038)",
        "runPods.extraEnv.MODEL_API_KEY: a run pod holds no model key",
        &["runPods.extraEnv.MODEL_API_KEY=x"],
    ),
    refused(
        "refused: a variable the operator sets itself (the build jobs)",
        "runPods.extraEnv.CARGO_BUILD_JOBS: the operator sets this variable itself",
        &["runPods.extraEnv.CARGO_BUILD_JOBS=8"],
    ),
    refused(
        "refused: a variable that is a number and not a text",
        "runPods.extraEnv.JOBS must be a text",
        &["runPods.extraEnv.JOBS=2"],
    ),
    refused(
        "refused: a CIDR that is none",
        "is not an IPv4 CIDR",
        &["runPods.networkPolicy.clusterCIDRs[0]=10.0.0.0/33"],
    ),
    refused(
        "refused: no label of the DNS pods",
        "runPods.networkPolicy.dnsPodLabels must name at least one label",
        &["runPods.networkPolicy.dnsPodLabels=null"],
    ),
    // The egress proxy (D15c): the checks of the coder chart's _validate.tpl, which RunPodSettings::validate repeats.
    refused(
        "refused: an allow-list of no host",
        "hold no host",
        &["json:runPods.egressProxy.allow=[]"],
    ),
    refused(
        "refused: an allow-list entry that is a URL",
        "is not a host name",
        &["runPods.egressProxy.extraAllow[0]=https://example.com"],
    ),
    refused(
        "refused: an allow-list entry with a port",
        "is not a host name",
        &["runPods.egressProxy.extraAllow[0]=example.com:443"],
    ),
    refused(
        "refused: an allow-list entry that is a wildcard",
        "is not a host name",
        &["runPods.egressProxy.extraAllow[0]=*.example.com"],
    ),
    refused(
        "refused: an allow-list entry that is an IP address",
        "ends in digits only",
        &["runPods.egressProxy.extraAllow[0]=10.0.0.1"],
    ),
    refused(
        "refused: an allow-list entry that is a bare suffix",
        "is a bare suffix",
        &["runPods.egressProxy.extraAllow[0]=.com"],
    ),
    refused(
        "refused: an entry of the default list that is none",
        "runPods.egressProxy.allow entry",
        &["runPods.egressProxy.allow[0]=not a host"],
    ),
    refused(
        "refused: an allow-list that is not a list",
        "must be a list of host names",
        &["runPods.egressProxy.extraAllow=example.com"],
    ),
    refused(
        "refused: no port for the proxy",
        "runPods.egressProxy.ports must be a non-empty list",
        &["json:runPods.egressProxy.ports=[]"],
    ),
    refused(
        "refused: port 0 for the proxy",
        "must be port numbers from 1 to 65535",
        &["json:runPods.egressProxy.ports=[0]"],
    ),
    refused(
        "refused: a port above 65535 for the proxy",
        "must be port numbers from 1 to 65535",
        &["json:runPods.egressProxy.ports=[70000]"],
    ),
    refused(
        "refused: no replica of the proxy",
        "runPods.egressProxy.replicas must be a whole number of at least 1",
        &["runPods.egressProxy.replicas=0"],
    ),
    refused(
        "refused: a NO_PROXY entry with a space",
        "extraNoProxy entries are names for NO_PROXY",
        &["runPods.egressProxy.extraNoProxy[0]=a b"],
    ),
    refused(
        "refused: a NO_PROXY entry with a comma",
        "extraNoProxy entries are names for NO_PROXY",
        &[r#"runPods.egressProxy.extraNoProxy[0]=a\,b"#],
    ),
    refused(
        "refused: a key of the egress proxy the operator does not read",
        "runPods.egressProxy.bogus is not a setting",
        &["runPods.egressProxy.bogus=1"],
    ),
    refused(
        "refused: the egress proxy null",
        "runPods.egressProxy must be a map",
        &["runPods.egressProxy=null"],
    ),
    refused(
        "refused: a resource of the egress proxy that is not a quantity",
        "must be a quantity",
        &["runPods.egressProxy.resources.limits.memory=lots"],
    ),
    // The git sandbox (D15d): the checks of the coder chart's _validate.tpl, which RunPodSettings::validate repeats, and no switch.
    refused(
        "refused: no memory limit for the git sandbox",
        "runPods.gitSandbox.resources.limits.memory is required",
        &["runPods.gitSandbox.resources.limits=null"],
    ),
    refused(
        "refused: a memory limit of the git sandbox that is not a quantity",
        "must be a quantity",
        &["runPods.gitSandbox.resources.limits.memory=lots"],
    ),
    refused(
        "refused: a request of the git sandbox that is not a quantity",
        "runPods.gitSandbox.resources.requests.cpu must be a quantity",
        &["runPods.gitSandbox.resources.requests.cpu=fast"],
    ),
    refused(
        "refused: a size of the sandbox's /tmp that is not a quantity",
        "runPods.gitSandbox.tmpSize must be a quantity above zero",
        &["runPods.gitSandbox.tmpSize=lots"],
    ),
    refused(
        "refused: a size of the sandbox's /tmp of zero (a tmpfs of size 0 has no limit)",
        "runPods.gitSandbox.tmpSize must be a quantity above zero",
        &["runPods.gitSandbox.tmpSize=0Mi"],
    ),
    refused(
        "refused: a size of the sandbox's /tmp with a milli suffix",
        "runPods.gitSandbox.tmpSize must be a quantity above zero",
        &["runPods.gitSandbox.tmpSize=100m"],
    ),
    refused(
        "refused: no command at once",
        "runPods.gitSandbox.maxCommands must be a whole number from 1 to 4096",
        &["runPods.gitSandbox.maxCommands=0"],
    ),
    refused(
        "refused: more than 4096 commands at once",
        "runPods.gitSandbox.maxCommands must be a whole number from 1 to 4096",
        &["runPods.gitSandbox.maxCommands=4097"],
    ),
    refused(
        "refused: a fraction of a command",
        "runPods.gitSandbox.maxCommands must be a whole number from 1 to 4096",
        &["runPods.gitSandbox.maxCommands=1.5"],
    ),
    refused(
        "refused: a switch for the git sandbox (it is on with run pods)",
        "runPods.gitSandbox.enabled is not a setting",
        &["runPods.gitSandbox.enabled=false"],
    ),
    refused(
        "refused: a key of the git sandbox the operator does not read",
        "runPods.gitSandbox.bogus is not a setting",
        &["runPods.gitSandbox.bogus=1"],
    ),
    refused(
        "refused: a key of the git sandbox's resources the operator does not read",
        "runPods.gitSandbox.resources.bogus is not a setting",
        &["runPods.gitSandbox.resources.bogus.memory=1Gi"],
    ),
    refused(
        "refused: the git sandbox null",
        "runPods.gitSandbox must be a map",
        &["runPods.gitSandbox=null"],
    ),
    refused(
        "refused: a variable of the proxy set by hand (HTTPS_PROXY)",
        "the operator sets the proxy variables of a run pod",
        &["runPods.extraEnv.HTTPS_PROXY=http://elsewhere"],
    ),
    refused(
        "refused: a variable of the proxy set by hand (no_proxy)",
        "the operator sets the proxy variables of a run pod",
        &["runPods.extraEnv.no_proxy=example.com"],
    ),
    refused(
        "refused: an IPv6 range among the ranges the proxy never reaches",
        "(IPv6 is denied, not allowed)",
        &["runPods.networkPolicy.blockedCIDRs[0]=fe80::/10"],
    ),
    refused(
        "refused: a PriorityClass name that is none",
        "runPods.priorityClassName must be the name of a PriorityClass",
        &["runPods.priorityClassName=Not A Name"],
    ),
];

/// Each on a render of its own.
pub const ALONE: &[Case] = &[
    refused(
        "refused: an agent class that is not the name of a RuntimeClass",
        "agent.runtimeClassName must be the name of a RuntimeClass",
        &["agent.runtimeClassName=Not A Class"],
    ),
    refused(
        "refused: a key of the agent block the operator does not read",
        "agent.bogus is not a setting",
        &["agent.bogus=1"],
    ),
    refused(
        "refused: the agent block null",
        "agent must be a map",
        &["agent=null"],
    ),
    // The network of a run pod is deny by default and has no switch (adam-rs ADR 0042, slice D15c): `false` is refused, `true` is tolerated and not written.
    refused(
        "refused: networkPolicy.enabled=false (it would be open egress: the policy that makes the egress proxy the one way out is always made)",
        "runPods.networkPolicy.enabled is no longer a choice",
        &[
            "tests/runpods.values.yaml",
            "runPods.networkPolicy.enabled=false",
        ],
    ),
    refused(
        "refused: runPods itself null",
        "runPods must be a map",
        &["runPods=null"],
    ),
    refused(
        "refused: runPods.enabled that is not a boolean",
        "runPods.enabled must be true or false",
        &["runPods.enabled=maybe"],
    ),
    // ANR-1339: an extraEgress rule is a map, and its `to` is checked as every other peer list's (a list, never a map; a peer that says
    // who; an ipBlock of every address refused), because run pods are deny by default and a peer of every address would be the policy's
    // whole point lost. The rule's `ports` are not validated here: the operator's binary judges them at start.
    refused(
        "refused: an extraEgress rule that is not a map",
        "runPods.networkPolicy.extraEgress[0] must be a NetworkPolicy egress rule",
        &[
            "tests/runpods.values.yaml",
            r#"json:runPods.networkPolicy.extraEgress=["open"]"#,
        ],
    ),
    refused(
        "refused: an extraEgress rule's peers as a map (a peer list is a list)",
        "runPods.networkPolicy.extraEgress[0].to must be a list of NetworkPolicy peers",
        &[
            "tests/runpods.values.yaml",
            r#"json:runPods.networkPolicy.extraEgress=[{"to":{"namespaceSelector":{}}}]"#,
        ],
    ),
    refused(
        "refused: an extraEgress peer ipBlock of every address",
        "runPods.networkPolicy.extraEgress[0].to: an ipBlock of 0.0.0.0/0 is every address",
        &[
            "tests/runpods.values.yaml",
            r#"json:runPods.networkPolicy.extraEgress=[{"to":[{"ipBlock":{"cidr":"0.0.0.0/0"}}]}]"#,
        ],
    ),
    refused(
        "refused: an extraEgress rule with no peer (a rule with no to is every destination)",
        "runPods.networkPolicy.extraEgress[0].to is required",
        &[
            "tests/runpods.values.yaml",
            r#"json:runPods.networkPolicy.extraEgress=[{"ports":[{"protocol":"TCP","port":443}]}]"#,
        ],
    ),
    refused(
        "refused: an extraEgress rule with an empty peers list (the same rule)",
        "runPods.networkPolicy.extraEgress[0].to is required",
        &[
            "tests/runpods.values.yaml",
            r#"json:runPods.networkPolicy.extraEgress=[{"to":[],"ports":[{"protocol":"TCP","port":443}]}]"#,
        ],
    ),
    refused(
        "refused: run pods and the API on, and no work volume among the coder defaults",
        "api.config.defaults.coder.workVolume is required while runPods.enabled",
        &["tests/api.values.yaml", "runPods.enabled=true"],
    ),
    refused(
        "refused: a size class list written by hand into the API's file",
        "api.config.defaults.runPodSizeClasses is the chart's",
        &[
            "tests/api.values.yaml",
            "api.config.defaults.runPodSizeClasses[0]=standard",
        ],
    ),
];
