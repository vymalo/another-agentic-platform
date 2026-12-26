# Changelog

## [0.24.0](https://github.com/vymalo/another-agentic-platform/compare/v0.23.0...v0.24.0) (2026-12-26)


### Features

* **coder:** run beside its run pods, with no GitHub account and a private CA ([#443](https://github.com/vymalo/another-agentic-platform/issues/443)) ([92eb2a3](https://github.com/vymalo/another-agentic-platform/commit/92eb2a3238b462cb10c402de1e980e7b10fda173))


### Chores

* **deploy:** bump operator and api to sha-2e255c6 ([7363a8e](https://github.com/vymalo/another-agentic-platform/commit/7363a8e7a70426b1042ca8a06d286755d54225a9))

## [0.23.0](https://github.com/vymalo/another-agentic-platform/compare/v0.22.0...v0.23.0) (2026-12-26)


### Features

* **forms:** a folder default may name the agent it is for ([#441](https://github.com/vymalo/another-agentic-platform/issues/441)) ([6ef7fcd](https://github.com/vymalo/another-agentic-platform/commit/6ef7fcd7c049e96a923db37ced86acdc22922bb2))


### Chores

* **deploy:** bump operator and api to sha-922f7ef ([375410b](https://github.com/vymalo/another-agentic-platform/commit/375410b442ac05c4d4457347490847dbfb57d375))

## [0.22.0](https://github.com/vymalo/another-agentic-platform/compare/v0.21.1...v0.22.0) (2026-12-25)


### Features

* **api:** requireApproval names the tools that wait for a person's yes ([#433](https://github.com/vymalo/another-agentic-platform/issues/433)) ([39f9000](https://github.com/vymalo/another-agentic-platform/commit/39f9000f68463beb0e4273bbecf1ede693792e43))


### Refactoring

* **xtask:** render-check.sh is gone, its checks are a cargo xtask job ([#437](https://github.com/vymalo/another-agentic-platform/issues/437)) ([03cf672](https://github.com/vymalo/another-agentic-platform/commit/03cf672c271e6f55fed4ee2936841346961888af))
* **xtask:** ten cluster tests are cargo xtask jobs ([#438](https://github.com/vymalo/another-agentic-platform/issues/438)) ([733c7b6](https://github.com/vymalo/another-agentic-platform/commit/733c7b66008af87553618aabb2fe495e07698699))
* **xtask:** the chart's image pins and the API's test files are cargo xtask jobs ([#435](https://github.com/vymalo/another-agentic-platform/issues/435)) ([f7f8782](https://github.com/vymalo/another-agentic-platform/commit/f7f878259ce00de3276da89800e72be04f85e315))
* **xtask:** the goldens and the operator's render checks are a cargo xtask job ([#436](https://github.com/vymalo/another-agentic-platform/issues/436)) ([9237737](https://github.com/vymalo/another-agentic-platform/commit/9237737bc2444fba2c9e21af12e744e2ef13a6b5))
* **xtask:** the last cluster tests are cargo xtask jobs ([#439](https://github.com/vymalo/another-agentic-platform/issues/439)) ([40fd709](https://github.com/vymalo/another-agentic-platform/commit/40fd7099618b53e5e291e17938832128f0bda4fd))
* **xtask:** the scripts of tools/ are cargo xtask jobs ([#434](https://github.com/vymalo/another-agentic-platform/issues/434)) ([46096d7](https://github.com/vymalo/another-agentic-platform/commit/46096d78f3ca6b578d2aa3ea4089680d1d6ab7df))


### Documentation

* **chart:** name AD-092 for cnpgRef, which is accepted ([#430](https://github.com/vymalo/another-agentic-platform/issues/430)) ([57a91f2](https://github.com/vymalo/another-agentic-platform/commit/57a91f2cd417e45379c252bc38cace00b8761b2e))
* **roadmap:** bring the roadmap up to date with main on 2026-12-24 ([#429](https://github.com/vymalo/another-agentic-platform/issues/429)) ([e339d55](https://github.com/vymalo/another-agentic-platform/commit/e339d55b4187209c2939dfd0206e917823611b06))


### Tests

* **e2e:** the gVisor job pins a Podman image that its registry keeps ([#440](https://github.com/vymalo/another-agentic-platform/issues/440)) ([aae9635](https://github.com/vymalo/another-agentic-platform/commit/aae9635bb195aa225f52511ad21a50c5577a4486))
* **operator:** prove two agents on the shared PostgreSQL server cannot read each other's database ([#431](https://github.com/vymalo/another-agentic-platform/issues/431)) ([cad2562](https://github.com/vymalo/another-agentic-platform/commit/cad2562d1ccaf4b0d40a05ce62421b63a91cc015))


### Chores

* **deploy:** bump operator and api to sha-03cf672 ([e8a936a](https://github.com/vymalo/another-agentic-platform/commit/e8a936a37f635deeb7ba994d5c65950e26304238))
* **deploy:** bump operator and api to sha-0cbd5da ([2d8ec05](https://github.com/vymalo/another-agentic-platform/commit/2d8ec0520e7d0920d849d4e52f5e8d524fda83f3))
* **deploy:** bump operator and api to sha-40fd709 ([23a1faf](https://github.com/vymalo/another-agentic-platform/commit/23a1faf2653b274c1188a985ac6ed0f198957ea4))
* **deploy:** bump operator and api to sha-733c7b6 ([fff299e](https://github.com/vymalo/another-agentic-platform/commit/fff299e9f2130a9eb4a9c4a70da7ed867c06882f))
* **deploy:** bump operator and api to sha-9237737 ([0348f2a](https://github.com/vymalo/another-agentic-platform/commit/0348f2af13d40c3c4e7cbeef442083053a4d3b93))
* **deploy:** bump operator and api to sha-f7f8782 ([97441a3](https://github.com/vymalo/another-agentic-platform/commit/97441a348ada298e5a37900d25063a1093ed739e))

## [0.21.1](https://github.com/vymalo/another-agentic-platform/compare/v0.21.0...v0.21.1) (2026-12-23)


### Bug Fixes

* **controller:** act at once on an edit of a release channel's config ([#425](https://github.com/vymalo/another-agentic-platform/issues/425)) ([3aeb74e](https://github.com/vymalo/another-agentic-platform/commit/3aeb74e8d9fefc2daf80bb82a30be72add988a50))
* **forms:** accept a model endpoint with no API key ([#426](https://github.com/vymalo/another-agentic-platform/issues/426)) ([515fae9](https://github.com/vymalo/another-agentic-platform/commit/515fae90bd872b54856d68afd6b626d8d8fbd147))


### Documentation

* **architecture:** list AD-091 and correct the count of decisions ([#424](https://github.com/vymalo/another-agentic-platform/issues/424)) ([8b5fcbc](https://github.com/vymalo/another-agentic-platform/commit/8b5fcbc9270440e9d9a2dc3b9b7456d1b9176dee))
* **architecture:** mark AD-092, a database on a CloudNativePG cluster, accepted ([#428](https://github.com/vymalo/another-agentic-platform/issues/428)) ([c5ad95f](https://github.com/vymalo/another-agentic-platform/commit/c5ad95f7ff3ea40b277cf3e7248fc99358d26e0e))


### Chores

* **deploy:** bump operator and api to sha-3aeb74e ([b7461aa](https://github.com/vymalo/another-agentic-platform/commit/b7461aae7706da5ac16e834ca402d496d9b20b4e))
* **deploy:** bump operator and api to sha-515fae9 ([78f74e5](https://github.com/vymalo/another-agentic-platform/commit/78f74e57647218b04403a096b7edb9a45f2d4645))
* **deploy:** bump operator and api to sha-87d6ac5 ([a6ef29c](https://github.com/vymalo/another-agentic-platform/commit/a6ef29cd33ffd3a067c98f79e4025523a869bd06))

## [0.21.0](https://github.com/vymalo/another-agentic-platform/compare/v0.20.0...v0.21.0) (2026-12-23)


### ⚠ BREAKING CHANGES

* **domain:** an A2A agent that has environment.audienceTokens now reports ConfigResolved=False (ConfigInvalid) and its changes are not applied until the tokens are removed. A release channel pinned to a revision that recorded them stops resolving.

### Features

* **domain:** refuse audience tokens for an A2A image ([#421](https://github.com/vymalo/another-agentic-platform/issues/421)) ([36f6f40](https://github.com/vymalo/another-agentic-platform/commit/36f6f4039df10af86b450ebea7fab95c9da367cd))


### Bug Fixes

* **api:** describe every member and status the Platform API answers ([#419](https://github.com/vymalo/another-agentic-platform/issues/419)) ([9299838](https://github.com/vymalo/another-agentic-platform/commit/9299838b0e9238bc3e3466fc40ae8c65cb0e0700))
* **platform-api:** accept application/yaml on the YAML export ([#415](https://github.com/vymalo/another-agentic-platform/issues/415)) ([a204071](https://github.com/vymalo/another-agentic-platform/commit/a2040710bbe063c75d9a6a88c1beb4e871805c10))
* **platform-api:** show blocked, not saving, for a refused config edit ([#423](https://github.com/vymalo/another-agentic-platform/issues/423)) ([c343141](https://github.com/vymalo/another-agentic-platform/commit/c343141d34aa8f85e32039f58d4935e5791d6edd))
* suspend stops an agent even when its settings are refused ([#422](https://github.com/vymalo/another-agentic-platform/issues/422)) ([37985ac](https://github.com/vymalo/another-agentic-platform/commit/37985ac97f9f9f0dcc53701a790d0de50563a3f0))


### Chores

* **deploy:** bump operator and api to sha-36f6f40 ([228eb4b](https://github.com/vymalo/another-agentic-platform/commit/228eb4be6085ed3a95765f9e35e0dcd58869dbc6))
* **deploy:** bump operator and api to sha-fbeef55 ([2389a98](https://github.com/vymalo/another-agentic-platform/commit/2389a98e8e02c3dac1edff4ebdb393f611eeebd3))

## [0.20.0](https://github.com/vymalo/another-agentic-platform/compare/v0.19.0...v0.20.0) (2026-12-23)


### Features

* **forms:** an agent form names shared environments, security profiles, tool universes and policies ([#407](https://github.com/vymalo/another-agentic-platform/issues/407)) ([def669a](https://github.com/vymalo/another-agentic-platform/commit/def669a313b5616fde7b3993426ed14fc00b3e9c))
* **platform-api:** verify DPoP proofs for sender-constrained tokens ([#408](https://github.com/vymalo/another-agentic-platform/issues/408)) ([2d0d095](https://github.com/vymalo/another-agentic-platform/commit/2d0d0958b5efe70686efb800e537fbbd460b3d62))


### Bug Fixes

* **operator:** refuse a port after the brackets of sharedPostgres.host ([#412](https://github.com/vymalo/another-agentic-platform/issues/412)) ([81cad07](https://github.com/vymalo/another-agentic-platform/commit/81cad077e4b1df9fc80ab20a42fa77695b607b91))
* **release:** wait for the registry before a pushed chart is tagged ([#409](https://github.com/vymalo/another-agentic-platform/issues/409)) ([f050152](https://github.com/vymalo/another-agentic-platform/commit/f0501525b6dadee654a5159f49ca74e6cfbd87ed))


### Tests

* **operator:** accept a release tag in the coder pin, with the digest still required ([#414](https://github.com/vymalo/another-agentic-platform/issues/414)) ([33b0851](https://github.com/vymalo/another-agentic-platform/commit/33b08516f679a019dd65a0b0fda5ad0d4ab4807f))


### Chores

* **deploy:** bump operator and api to sha-383e42d ([fd7f14b](https://github.com/vymalo/another-agentic-platform/commit/fd7f14b860a069721f53a90a3224e0bc1e508906))
* **deploy:** bump operator and api to sha-81cad07 ([d45d408](https://github.com/vymalo/another-agentic-platform/commit/d45d408b86f818857b2f4221fbef8fdc2450ab8e))
* **deploy:** bump operator and api to sha-def669a ([16f0f6f](https://github.com/vymalo/another-agentic-platform/commit/16f0f6f2f9b35532934624ea2ad61891e027aa2c))
* **deploy:** bump operator and api to sha-f050152 ([386b5d6](https://github.com/vymalo/another-agentic-platform/commit/386b5d6ad4fb7414f777268388f7da504e5253ae))
* **deps:** move the coder image and the adam pin to 0.41.0 ([#410](https://github.com/vymalo/another-agentic-platform/issues/410)) ([544af6e](https://github.com/vymalo/another-agentic-platform/commit/544af6e15a8fec9b344e22689eaa1843c3d55611))
* **skills:** update aa-hexagonal and aa-madr to fix two script crashes ([#413](https://github.com/vymalo/another-agentic-platform/issues/413)) ([840110d](https://github.com/vymalo/another-agentic-platform/commit/840110d88c30cac77c8ba807885507d129ef7eb0))

## [0.19.0](https://github.com/vymalo/another-agentic-platform/compare/v0.18.0...v0.19.0) (2026-12-21)


### Features

* **controller:** a ToolUniverse reports a broken chain and unknown include names (AD-089) ([#405](https://github.com/vymalo/another-agentic-platform/issues/405)) ([bef5945](https://github.com/vymalo/another-agentic-platform/commit/bef59454536b6ecaa33f4afde62e5dba41317714))


### Chores

* **deploy:** bump operator and api to sha-0c6d670 ([ac2334b](https://github.com/vymalo/another-agentic-platform/commit/ac2334bd2f1fe384a532945445edc09b2286c12b))

## [0.18.0](https://github.com/vymalo/another-agentic-platform/compare/v0.17.2...v0.18.0) (2026-12-20)


### Features

* **api:** add the AgentEnvironment kind and a pure environmentRef resolution ([#385](https://github.com/vymalo/another-agentic-platform/issues/385)) ([f3768c1](https://github.com/vymalo/another-agentic-platform/commit/f3768c12d90a4edb520dc08e52cf3088b237beeb))
* **api:** add the AgentRevision kind and the operator's snapshot writer ([#386](https://github.com/vymalo/another-agentic-platform/issues/386)) ([31742d2](https://github.com/vymalo/another-agentic-platform/commit/31742d2e2e920e1e0b2d95e4a291b5977a1d035a))
* **api:** AgentRoute CRD and the RouteProvider port with a Memory and a none provider (AD-090) ([#380](https://github.com/vymalo/another-agentic-platform/issues/380)) ([9e16229](https://github.com/vymalo/another-agentic-platform/commit/9e16229c6528067352d587e6aa69558bb1ba6df8))
* **api:** pin a release channel to an AgentRevision with revisionRef ([#388](https://github.com/vymalo/another-agentic-platform/issues/388)) ([595fb1d](https://github.com/vymalo/another-agentic-platform/commit/595fb1defd689583e57ceb524cf918e83977a425))
* **api:** scaffold the shared kinds: ref fields, closed kinds, read rights ([#383](https://github.com/vymalo/another-agentic-platform/issues/383)) ([def181d](https://github.com/vymalo/another-agentic-platform/commit/def181d433e5e4841bc532210079a3f6f2c7d52f))
* **api:** store.postgres.cnpgRef — the operator makes the CloudNativePG Database, role and Secret, or reads a given one (AD-024, proposed) ([#374](https://github.com/vymalo/another-agentic-platform/issues/374)) ([959c365](https://github.com/vymalo/another-agentic-platform/commit/959c365134a0d64d6c11907dc7488533eacd0037))
* **api:** the AccessPolicy kind and the pure audience resolution (AD-091) ([#382](https://github.com/vymalo/another-agentic-platform/issues/382)) ([4569fb7](https://github.com/vymalo/another-agentic-platform/commit/4569fb74501d55081417f9ebd2cf8b6d594cfd18))
* **api:** the orchestrator reads an App by its webhook hook on the workload listener ([#367](https://github.com/vymalo/another-agentic-platform/issues/367)) ([2d6fe01](https://github.com/vymalo/another-agentic-platform/commit/2d6fe0146c76c00390edefa0685f65dcaefbab5e))
* **api:** the SecurityProfile kind and a pure reading of it (AD-089) ([#384](https://github.com/vymalo/another-agentic-platform/issues/384)) ([e7a7a53](https://github.com/vymalo/another-agentic-platform/commit/e7a7a5366c939ebcc83a486c14f664d767bbfd97))
* **api:** ToolUniverse CRD, a pure flatten and an include narrowing (AD-089) ([#381](https://github.com/vymalo/another-agentic-platform/issues/381)) ([5030c92](https://github.com/vymalo/another-agentic-platform/commit/5030c9227ccb4212b27a17fee6e3bcfbc9db54b4))
* **api:** type, transport and visibility on ToolProvider (AD-089) ([#379](https://github.com/vymalo/another-agentic-platform/issues/379)) ([e60e817](https://github.com/vymalo/another-agentic-platform/commit/e60e817d62726f30d3a50a7e05ed97d76779e985))
* **domain:** read authorization.policyRef from an AccessPolicy (AD-091) ([#399](https://github.com/vymalo/another-agentic-platform/issues/399)) ([f656ed8](https://github.com/vymalo/another-agentic-platform/commit/f656ed841570c42370259523dbd63e6e373906f8))
* **domain:** read environmentRef from an AgentEnvironment (AD-088) ([#394](https://github.com/vymalo/another-agentic-platform/issues/394)) ([8bbdfb1](https://github.com/vymalo/another-agentic-platform/commit/8bbdfb181a8ba6385ef9322bd7f97bb13f1c6888))
* **domain:** read securityRef from a SecurityProfile and check image digests (AD-089) ([#396](https://github.com/vymalo/another-agentic-platform/issues/396)) ([cf6bb71](https://github.com/vymalo/another-agentic-platform/commit/cf6bb71af94b42600ad2cffdf238ab02d530b89d))
* **domain:** read toolUniverseRef from a ToolUniverse chain (AD-089) ([#398](https://github.com/vymalo/another-agentic-platform/issues/398)) ([c363256](https://github.com/vymalo/another-agentic-platform/commit/c36325652b6c110f19f4b501cb4d1166c3f22b45))
* **forms:** defaults.store.cnpgRef, a database on a Cluster someone else made (AD-024) ([#378](https://github.com/vymalo/another-agentic-platform/issues/378)) ([f5ce8c2](https://github.com/vymalo/another-agentic-platform/commit/f5ce8c242f213439231720d70ed80b853f6903d9))
* **operator:** the Platform API's default store may be the shared PostgreSQL cluster ([#371](https://github.com/vymalo/another-agentic-platform/issues/371)) ([14d3c34](https://github.com/vymalo/another-agentic-platform/commit/14d3c34769386cf5469f7956819d750deb8d70ab))
* **platform-api:** read the revisions of an agent (AD-088) ([#404](https://github.com/vymalo/another-agentic-platform/issues/404)) ([ad227dc](https://github.com/vymalo/another-agentic-platform/commit/ad227dc3caf4c5d8d03dabaf298b8b11f445575c))
* **platform-api:** routes for AgentRoute (AD-090) ([#400](https://github.com/vymalo/another-agentic-platform/issues/400)) ([0d45818](https://github.com/vymalo/another-agentic-platform/commit/0d458185d4ac4286736c896022777156349670f5))
* **platform-api:** routes for environments, security profiles, tool universes and policies (AD-088..AD-091) ([#395](https://github.com/vymalo/another-agentic-platform/issues/395)) ([2ca31af](https://github.com/vymalo/another-agentic-platform/commit/2ca31af07f516bb823b3813f48405032b2e733b4))
* **route:** the ingress route provider, the route controller and the chart values (AD-090) ([#389](https://github.com/vymalo/another-agentic-platform/issues/389)) ([f3627b4](https://github.com/vymalo/another-agentic-platform/commit/f3627b4834f7d0425c3d66ba3dbad1702c537c88))
* **store-cnpg:** remove the ensure-absent role entry once CloudNativePG dropped the role ([#377](https://github.com/vymalo/another-agentic-platform/issues/377)) ([bba93a5](https://github.com/vymalo/another-agentic-platform/commit/bba93a523813c84cbdcbc351b3ff0c55d497eeb4))


### Bug Fixes

* **api:** an AgentEnvironment with no volumes or audience tokens is admitted ([#397](https://github.com/vymalo/another-agentic-platform/issues/397)) ([6bd2767](https://github.com/vymalo/another-agentic-platform/commit/6bd2767fce50055737838586ec5c4fea2d907bca))
* **controller:** the present Retain always wins, and kept data stays kept ([#392](https://github.com/vymalo/another-agentic-platform/issues/392)) ([e99c188](https://github.com/vymalo/another-agentic-platform/commit/e99c188af9559484db5cd8478fe7f495abf85918))
* finish the CRD series (kind-neutral text, ToolUniverse wake, aapctl and Platform API reusable refs) ([#402](https://github.com/vymalo/another-agentic-platform/issues/402)) ([39490dd](https://github.com/vymalo/another-agentic-platform/commit/39490dda170463abf2ffdad1def33aebbd1fc9bb))
* **github-app:** write the webhook secret and the private key at separate paths ([#369](https://github.com/vymalo/another-agentic-platform/issues/369)) ([3470e72](https://github.com/vymalo/another-agentic-platform/commit/3470e726327f367c53fbf0c991be758e186adab0))


### Refactoring

* **controller:** one helper makes the controller of a shared kind ([#393](https://github.com/vymalo/another-agentic-platform/issues/393)) ([39e5536](https://github.com/vymalo/another-agentic-platform/commit/39e5536f3f69f6b7aeed6641e1ecf23cf39c1e9e))


### Documentation

* **crds:** fit the github.identity description on its CRD page; sp_api_store takes no arguments ([#373](https://github.com/vymalo/another-agentic-platform/issues/373)) ([f42052c](https://github.com/vymalo/another-agentic-platform/commit/f42052cc49a1376f322f6f1cccca062cdf8240ff))
* **domain:** move the release-channel section to its own page ([#387](https://github.com/vymalo/another-agentic-platform/issues/387)) ([4e8648c](https://github.com/vymalo/another-agentic-platform/commit/4e8648cb3ce24504f6d11f73437b0a267c54a4d9))
* **roadmap:** correct the CPU guard and release channel rows ([#370](https://github.com/vymalo/another-agentic-platform/issues/370)) ([a9fa2e4](https://github.com/vymalo/another-agentic-platform/commit/a9fa2e49ee8c99b18104033a231424eff6f02a8a))
* the webhooks ADR is 0136, not 0135 ([#366](https://github.com/vymalo/another-agentic-platform/issues/366)) ([bbea523](https://github.com/vymalo/another-agentic-platform/commit/bbea523db05d8ff84a64f695d7ee877c0ba5d90c))


### Tests

* **e2e:** the coder e2e expects list on CloudNativePG clusters ([#390](https://github.com/vymalo/another-agentic-platform/issues/390)) ([d6c8b20](https://github.com/vymalo/another-agentic-platform/commit/d6c8b20d49e7f1e2c62a60df72cc61b5011ed1a6))
* **e2e:** the CPU guard in the adam parity test and a kind canary with metrics-server (Q179, S7) ([#358](https://github.com/vymalo/another-agentic-platform/issues/358)) ([a2be1d0](https://github.com/vymalo/another-agentic-platform/commit/a2be1d046a33e910c38837b5a4a3f5a4bc757087))
* **e2e:** the real coder flags a run pod that burns CPU with no tool in use ([#376](https://github.com/vymalo/another-agentic-platform/issues/376)) ([373b4a1](https://github.com/vymalo/another-agentic-platform/commit/373b4a1d90f5796d04c0f145388acbbb1766468f))
* **e2e:** the shared kinds, their refs and a route on a kind cluster ([#403](https://github.com/vymalo/another-agentic-platform/issues/403)) ([e377ae1](https://github.com/vymalo/another-agentic-platform/commit/e377ae1a2301575fa9c168ba4dc2e700b9dda6b3))
* **operator:** sp_api_store takes no arguments ([#375](https://github.com/vymalo/another-agentic-platform/issues/375)) ([0a92dd3](https://github.com/vymalo/another-agentic-platform/commit/0a92dd3339f5b8af9bb95cbaaa211f9394e808c8))


### Continuous Integration

* **e2e:** pre-load the local-path helper image and give it more time in gvisor-k3d ([#401](https://github.com/vymalo/another-agentic-platform/issues/401)) ([c8d651f](https://github.com/vymalo/another-agentic-platform/commit/c8d651f8a30eea64da91d2174aaa66c0c1f29edb))
* **operator:** the CPU guard end-to-end gates the image push (Q207) ([#372](https://github.com/vymalo/another-agentic-platform/issues/372)) ([52f27ee](https://github.com/vymalo/another-agentic-platform/commit/52f27ee2ccd67b428f2f43ac6a04ed076ed57b56))


### Chores

* **deploy:** bump operator and api to sha-31742d2 ([d4273ed](https://github.com/vymalo/another-agentic-platform/commit/d4273ed6a2800b2635817522accd232944efaacc))
* **deploy:** bump operator and api to sha-39490dd ([6da9b1c](https://github.com/vymalo/another-agentic-platform/commit/6da9b1c369cd501a69d8fe06b24e88301333acf9))
* **deploy:** bump operator and api to sha-39e5536 ([c18b6da](https://github.com/vymalo/another-agentic-platform/commit/c18b6daf5fba5e0d2472d3f97cc95f00e4e07f1d))
* **deploy:** bump operator and api to sha-4569fb7 ([447964b](https://github.com/vymalo/another-agentic-platform/commit/447964b8e74d6f044eb8f4723ac75390065da89b))
* **deploy:** bump operator and api to sha-5030c92 ([c025561](https://github.com/vymalo/another-agentic-platform/commit/c025561b165a58d00c20bfeb01da6bc2b5052b38))
* **deploy:** bump operator and api to sha-52f27ee ([c9e2352](https://github.com/vymalo/another-agentic-platform/commit/c9e2352ba94796ebeb1ec38e40e3dbdeb3ef0d9a))
* **deploy:** bump operator and api to sha-8bbdfb1 ([dde18cd](https://github.com/vymalo/another-agentic-platform/commit/dde18cd81080ee0dd5e2b01655f261c726e7a04e))
* **deploy:** bump operator and api to sha-9e16229 ([8fbc5f7](https://github.com/vymalo/another-agentic-platform/commit/8fbc5f79221897b5db71287eee52e2b05fcf6d9d))
* **deploy:** bump operator and api to sha-a2be1d0 ([7e4c485](https://github.com/vymalo/another-agentic-platform/commit/7e4c485e6f863e6283e9268839dd2e958b412117))
* **deploy:** bump operator and api to sha-c363256 ([3a5d319](https://github.com/vymalo/another-agentic-platform/commit/3a5d3192b6fef891a10f052ca2c75ed2ed1b885c))
* **deploy:** bump operator and api to sha-e60e817 ([9370eca](https://github.com/vymalo/another-agentic-platform/commit/9370ecab5471feac6ec80e13248f3ebc49e5a537))
* **deploy:** bump operator and api to sha-f3627b4 ([2073fa1](https://github.com/vymalo/another-agentic-platform/commit/2073fa1f1875ec39054e5f8032a40dac10a92205))
* **deploy:** bump operator and api to sha-f3768c1 ([14a444a](https://github.com/vymalo/another-agentic-platform/commit/14a444a543b87ada5311c83ffcb895bacba7d494))
* **deploy:** bump operator and api to sha-f656ed8 ([c1c85cc](https://github.com/vymalo/another-agentic-platform/commit/c1c85cc70be8269bd364a5fc13309698864929fe))

## [0.17.2](https://github.com/vymalo/another-agentic-platform/compare/v0.17.1...v0.17.2) (2026-12-18)


### Documentation

* **roadmap:** refresh the rows to main of 2026-12-18 ([#357](https://github.com/vymalo/another-agentic-platform/issues/357)) ([8f9745d](https://github.com/vymalo/another-agentic-platform/commit/8f9745d22e8cc5599d65d08a49a6c60f0bc9192e))

## [0.17.1](https://github.com/vymalo/another-agentic-platform/compare/v0.17.0...v0.17.1) (2026-12-18)


### Documentation

* **agents:** point to the aa-hexagonal skill ([#355](https://github.com/vymalo/another-agentic-platform/issues/355)) ([7718aa6](https://github.com/vymalo/another-agentic-platform/commit/7718aa6a66c858efad7588cd89cb706e9412a434))

## [0.17.0](https://github.com/vymalo/another-agentic-platform/compare/v0.16.0...v0.17.0) (2026-12-16)


### Features

* **chart:** the CPU guard of run pods (S6) ([#349](https://github.com/vymalo/another-agentic-platform/issues/349)) ([352d92f](https://github.com/vymalo/another-agentic-platform/commit/352d92f331e9b3ae282391f30e03fe2e9de2333e))


### Chores

* **deploy:** bump operator and api to sha-3e978f8 ([41db3f0](https://github.com/vymalo/another-agentic-platform/commit/41db3f00991b909c14f878b913c7207ab2833448))

## [0.16.0](https://github.com/vymalo/another-agentic-platform/compare/v0.15.0...v0.16.0) (2026-12-16)


### ⚠ BREAKING CHANGES

* **operator:** pin adam-rs v0.37.0, drop binary adam-coder, label run pods managed-by adam-agent ([#345](https://github.com/vymalo/another-agentic-platform/issues/345))
* **auth:** refuse a token that carries cnf; weekly chain-e2e with an alert ([#343](https://github.com/vymalo/another-agentic-platform/issues/343))

### Features

* **activator:** echo the release and serve the card params of release-channels/v1 (ANR-965) ([#346](https://github.com/vymalo/another-agentic-platform/issues/346)) ([559347b](https://github.com/vymalo/another-agentic-platform/commit/559347ba07a011f9592a567233ad84f435544c5f))
* **auth:** refuse a token that carries cnf; weekly chain-e2e with an alert ([#343](https://github.com/vymalo/another-agentic-platform/issues/343)) ([8349b60](https://github.com/vymalo/another-agentic-platform/commit/8349b605ce5eaf5453843ffef094252a582d086c))
* **operator:** pin adam-rs v0.37.0, drop binary adam-coder, label run pods managed-by adam-agent ([#345](https://github.com/vymalo/another-agentic-platform/issues/345)) ([e3741b6](https://github.com/vymalo/another-agentic-platform/commit/e3741b6bfb7d2483a29c9ad0d50d48c6dab705c6))
* **store-postgres:** a database and a role of an agent's own on one shared PostgreSQL cluster (AD-024 amendment proposed) ([#350](https://github.com/vymalo/another-agentic-platform/issues/350)) ([58c56fd](https://github.com/vymalo/another-agentic-platform/commit/58c56fd5da4287f998ec72b5438ab08e15821c6b))


### Bug Fixes

* **operator:** simplify the shared PostgreSQL host check for clippy nonminimal_bool ([#352](https://github.com/vymalo/another-agentic-platform/issues/352)) ([40eedba](https://github.com/vymalo/another-agentic-platform/commit/40eedbaa277bb454b71793bfe5be6ce4d386a136))


### Documentation

* **extensions:** release-channels/v1 is accepted ([#347](https://github.com/vymalo/another-agentic-platform/issues/347)) ([51873d3](https://github.com/vymalo/another-agentic-platform/commit/51873d3679ed8bf4c9657281ea399019599e1197))
* **operator:** decide the gVisor policy of P-040 and add the limits canary ([#342](https://github.com/vymalo/another-agentic-platform/issues/342)) ([beaaeb4](https://github.com/vymalo/another-agentic-platform/commit/beaaeb4d0daad49538078e53ff440736397258e7))


### Build System

* **deps:** move reqwest to 0.13 ([#348](https://github.com/vymalo/another-agentic-platform/issues/348)) ([2124744](https://github.com/vymalo/another-agentic-platform/commit/21247447ec6175f6a6aaca8ed75de19a97ff265f))


### Chores

* **deploy:** bump operator and api to sha-58c56fd ([d077c15](https://github.com/vymalo/another-agentic-platform/commit/d077c15977afa46303f6e9efd50448266cac8ce7))
* **deploy:** bump operator and api to sha-beaaeb4 ([0610c19](https://github.com/vymalo/another-agentic-platform/commit/0610c192b354b765bd213045adae4f4230187c33))
* **deploy:** bump operator and api to sha-e3741b6 ([2ac08b6](https://github.com/vymalo/another-agentic-platform/commit/2ac08b644112b0a86862ee67371d25f7f53a0f85))

## [0.15.0](https://github.com/vymalo/another-agentic-platform/compare/v0.14.0...v0.15.0) (2026-12-14)


### ⚠ BREAKING CHANGES

* **controller:** the activator is the permanent front of a service name, with a wake per revision (ANR-965) ([#341](https://github.com/vymalo/another-agentic-platform/issues/341))
* **tls:** move every TLS stack to aws-lc-rs with hybrid X25519MLKEM768 (post-quantum, platform slice) ([#339](https://github.com/vymalo/another-agentic-platform/issues/339))

### Features

* **controller:** the activator is the permanent front of a service name, with a wake per revision (ANR-965) ([#341](https://github.com/vymalo/another-agentic-platform/issues/341)) ([a28bc5c](https://github.com/vymalo/another-agentic-platform/commit/a28bc5cac87a512bcec3c276d8a76315b73b6db5))
* **controller:** the default channel's revision is the service's workload (ANR-965) ([#338](https://github.com/vymalo/another-agentic-platform/issues/338)) ([65c8a69](https://github.com/vymalo/another-agentic-platform/commit/65c8a6992da608e4d70b6fe37ce451910dfb0cdd))
* **tls:** move every TLS stack to aws-lc-rs with hybrid X25519MLKEM768 (post-quantum, platform slice) ([#339](https://github.com/vymalo/another-agentic-platform/issues/339)) ([d550314](https://github.com/vymalo/another-agentic-platform/commit/d5503140a8b0178ada515caa2f98198d334a18cd))


### Chores

* **deploy:** bump operator and api to sha-d550314 ([3d35d42](https://github.com/vymalo/another-agentic-platform/commit/3d35d424c4f4555483d1a3ec0eeb31c2994342a8))

## [0.14.0](https://github.com/vymalo/another-agentic-platform/compare/v0.13.0...v0.14.0) (2026-12-14)


### Features

* **activity-http:** retire a drained revision on the agent's per-revision answer (R4b adapter, ANR-965) ([#335](https://github.com/vymalo/another-agentic-platform/issues/335)) ([6c6dd4d](https://github.com/vymalo/another-agentic-platform/commit/6c6dd4d0e1ec774afe9283ac01bc23e29261e9c9))
* **controller:** keep a draining revision up, drain behind its own switch, listener for every adam service (R4b, ANR-965) ([#337](https://github.com/vymalo/another-agentic-platform/issues/337)) ([7e4b6a4](https://github.com/vymalo/another-agentic-platform/commit/7e4b6a43146b4cd3c882fd6244b7d0a18fae11fa))


### Chores

* **deploy:** bump operator and api to sha-e54035c ([13df3a0](https://github.com/vymalo/another-agentic-platform/commit/13df3a09d60b6ec925cf4dad137da0d03f425749))

## [0.13.0](https://github.com/vymalo/another-agentic-platform/compare/v0.12.0...v0.13.0) (2026-12-12)


### Features

* **activator:** feed the release channels from status.channels (R5b, ANR-965) ([#333](https://github.com/vymalo/another-agentic-platform/issues/333)) ([1bff2fa](https://github.com/vymalo/another-agentic-platform/commit/1bff2fa052dcbd326e4bf0d646cb33dde56b6105))
* **controller:** retire a drained revision through a per-revision activity port (R4b, ANR-965) ([#334](https://github.com/vymalo/another-agentic-platform/issues/334)) ([b0449e1](https://github.com/vymalo/another-agentic-platform/commit/b0449e105518d1e248b1f000f763995eeb53fac7))
* **domain:** run the coder as the coder profile of adam-agent (PLAT-3, slice 1) ([#330](https://github.com/vymalo/another-agentic-platform/issues/330)) ([66d5088](https://github.com/vymalo/another-agentic-platform/commit/66d5088fac843695e3fe3239e1ef5d5cc9c49f40))
* **forms:** write binary adam-agent for a new coder (PLAT-3, slice 2) ([#332](https://github.com/vymalo/another-agentic-platform/issues/332)) ([4623d02](https://github.com/vymalo/another-agentic-platform/commit/4623d022ff7e166078af1f20358a59e8c55d858d))


### Chores

* **deploy:** bump operator and api to sha-1bff2fa ([13f86c6](https://github.com/vymalo/another-agentic-platform/commit/13f86c65932096965a0dfb69cf8a548ab16d72b8))
* **deploy:** bump operator and api to sha-4623d02 ([60b3be9](https://github.com/vymalo/another-agentic-platform/commit/60b3be91a661c935870173657ae852fc5eccd41f))
* **deploy:** bump operator and api to sha-66d5088 ([c4de867](https://github.com/vymalo/another-agentic-platform/commit/c4de86769ca81f61285f8c40f59095542406a794))
* **deploy:** bump operator and api to sha-69725a8 ([bd28ac7](https://github.com/vymalo/another-agentic-platform/commit/bd28ac78aaef4cbb8764caca2b3e1fc4d1a32a26))

## [0.12.0](https://github.com/vymalo/another-agentic-platform/compare/v0.11.0...v0.12.0) (2026-12-11)


### Features

* **activator:** route a release channel to its revision's workload (R5a) ([#329](https://github.com/vymalo/another-agentic-platform/issues/329)) ([e754385](https://github.com/vymalo/another-agentic-platform/commit/e754385c5da440b31a3968c96c59e368adddad36))
* **controller:** write status.revisions so revision numbers are remembered (R4a, ANR-965) ([#327](https://github.com/vymalo/another-agentic-platform/issues/327)) ([6fc2818](https://github.com/vymalo/another-agentic-platform/commit/6fc281860862a5e730f6ca9502e406f0d3481816))


### Chores

* **deploy:** bump operator and api to sha-6fc2818 ([2ead18d](https://github.com/vymalo/another-agentic-platform/commit/2ead18d9411c1dda444ec87bced15ee9f6ecb270))
* **deploy:** bump operator and api to sha-7318b0d ([a1cb025](https://github.com/vymalo/another-agentic-platform/commit/a1cb02555088076e409e7321c6a16cf1eed5695c))

## [0.11.0](https://github.com/vymalo/another-agentic-platform/compare/v0.10.1...v0.11.0) (2026-12-10)


### Features

* **domain:** a workload per live release revision (R3a, ANR-965) ([#325](https://github.com/vymalo/another-agentic-platform/issues/325)) ([3127086](https://github.com/vymalo/another-agentic-platform/commit/3127086b029f3f472a49a024039b16b195f2e75d))
* **domain:** resolve release channels into named revisions (R2, ANR-965) ([#321](https://github.com/vymalo/another-agentic-platform/issues/321)) ([4e61e7d](https://github.com/vymalo/another-agentic-platform/commit/4e61e7d6426a051c751b02638a38b0a055b2c08f))


### Tests

* **controller:** replace the deprecated fetch_update in the meter lease test ([#324](https://github.com/vymalo/another-agentic-platform/issues/324)) ([926c57f](https://github.com/vymalo/another-agentic-platform/commit/926c57f167060990ee5d3196abc0b7c34049e534))


### Continuous Integration

* cap the branch-delete cleanup at the delete run's creation time ([#323](https://github.com/vymalo/another-agentic-platform/issues/323)) ([2ea9d80](https://github.com/vymalo/another-agentic-platform/commit/2ea9d8021b771dae9e1cf4aa390b3b348dae3d7d))


### Chores

* **deploy:** bump operator and api to sha-4e61e7d ([ff7bb95](https://github.com/vymalo/another-agentic-platform/commit/ff7bb95682b2a072502038d4d37028d1e48a43cc))
* **deploy:** bump operator and api to sha-926c57f ([65f1e97](https://github.com/vymalo/another-agentic-platform/commit/65f1e97c02fc065ce2ce1997bd9a49cced0dc64f))

## [0.10.1](https://github.com/vymalo/another-agentic-platform/compare/v0.10.0...v0.10.1) (2026-12-10)


### Refactoring

* **usage-otlp:** replace fetch_update with a compare-exchange loop ([#319](https://github.com/vymalo/another-agentic-platform/issues/319)) ([bc50e2c](https://github.com/vymalo/another-agentic-platform/commit/bc50e2c4edcd591e96a65843e5e627bf8de29588))


### Chores

* **deploy:** bump operator and api to sha-0ec9912 ([a4d3e8e](https://github.com/vymalo/another-agentic-platform/commit/a4d3e8ef6c6c04ba7967f284de60b59f8bbc14d4))
* **deploy:** bump operator and api to sha-3b8c65e ([0a1f302](https://github.com/vymalo/another-agentic-platform/commit/0a1f3023d6632e48977b21899d6b25f1413392df))
* **deploy:** move the CloudNativePG pin to 1.31.0-rc2 (PLAT-7, ANR-1081) ([#318](https://github.com/vymalo/another-agentic-platform/issues/318)) ([0ec9912](https://github.com/vymalo/another-agentic-platform/commit/0ec9912764e8b13c127b1a54f6b6edff2b6257ca))

## [0.10.0](https://github.com/vymalo/another-agentic-platform/compare/v0.9.2...v0.10.0) (2026-12-10)


### Features

* **api:** a limit of agents per owner, which a request may lower ([#305](https://github.com/vymalo/another-agentic-platform/issues/305)) ([1cf2ec4](https://github.com/vymalo/another-agentic-platform/commit/1cf2ec47986d3ccf42c1850217cf89c2f8b4639a))
* **forms:** folder defaults carry variables, Secret variables and dotfiles for every folder agent ([#307](https://github.com/vymalo/another-agentic-platform/issues/307)) ([7fe40e1](https://github.com/vymalo/another-agentic-platform/commit/7fe40e1ef3f74fdd40fb62f01bab5b3a40df843b))
* **operator:** agents sleep when idle and wake on a request: the activator command, the form's idleTimeout and agent pods' size weight ([#311](https://github.com/vymalo/another-agentic-platform/issues/311)) ([4ebc655](https://github.com/vymalo/another-agentic-platform/commit/4ebc65588cf94bdb9cb0748acc0becf18b38fa16))


### Bug Fixes

* **api:** bound audienceTokens in the AgentConfig schema as the validator does ([#302](https://github.com/vymalo/another-agentic-platform/issues/302)) ([ea85b64](https://github.com/vymalo/another-agentic-platform/commit/ea85b641615ee6a5eb2c30bf1093a57476fd4343))
* **deps:** move to jsonwebtoken 12 (ed25519-dalek 3), dropping curve25519-dalek 4.1.3 (RUSTSEC-2026-0620) ([#316](https://github.com/vymalo/another-agentic-platform/issues/316)) ([b87aa0c](https://github.com/vymalo/another-agentic-platform/commit/b87aa0cca83127d94be45560ad1e0155a22e7552))
* **deps:** serde_json 1.0.157, past three RUSTSEC advisories ([#306](https://github.com/vymalo/another-agentic-platform/issues/306)) ([422bb7d](https://github.com/vymalo/another-agentic-platform/commit/422bb7d65c6f303db0e595c7ef9c197af0bb09a2))
* **docs:** regenerate the AgentConfig CRD pages ([#300](https://github.com/vymalo/another-agentic-platform/issues/300)) ([8a43531](https://github.com/vymalo/another-agentic-platform/commit/8a435316ff1532184ba95bd31cd432e321ed2f99))


### Refactoring

* **meter:** move the pod-minute meter into the aap-meter crate ([#314](https://github.com/vymalo/another-agentic-platform/issues/314)) ([c2331c1](https://github.com/vymalo/another-agentic-platform/commit/c2331c1beb297e0ae5ea12f64f9a6cf898544953))


### Documentation

* **api:** the wire, standard for every client and compact for first-party clients ([#304](https://github.com/vymalo/another-agentic-platform/issues/304)) ([4d7057c](https://github.com/vymalo/another-agentic-platform/commit/4d7057c9d3a135f756799af3d31407cc0ff6b382))
* **architecture:** split the building block view and add component views ([#313](https://github.com/vymalo/another-agentic-platform/issues/313)) ([8ccbbeb](https://github.com/vymalo/another-agentic-platform/commit/8ccbbebbdfae6161956a67be13513da04c1e1152))
* **roadmap:** aap-meter, nextest and the block pages ([#317](https://github.com/vymalo/another-agentic-platform/issues/317)) ([ffe11b4](https://github.com/vymalo/another-agentic-platform/commit/ffe11b4591ad96cad21e4249952b40021b5266d2))
* **roadmap:** refresh every row to main of 2026-12-08 ([#309](https://github.com/vymalo/another-agentic-platform/issues/309)) ([450e3cf](https://github.com/vymalo/another-agentic-platform/commit/450e3cf42d9b82b6c397c70ba8f7796d9e8db0c0))
* settle whether the default agent image has the egress proxy and git sandbox ([#310](https://github.com/vymalo/another-agentic-platform/issues/310)) ([3afc75c](https://github.com/vymalo/another-agentic-platform/commit/3afc75c98844f5baeaa0b72af0f0b577c350fa90))


### Build System

* move Node to 26 ([#303](https://github.com/vymalo/another-agentic-platform/issues/303)) ([f8c49e6](https://github.com/vymalo/another-agentic-platform/commit/f8c49e657c2df561a76062496c05d215f2f1918f))


### Continuous Integration

* **docs-site:** move upload-pages-artifact to v5, off Node 20 ([#308](https://github.com/vymalo/another-agentic-platform/issues/308)) ([f37cf2c](https://github.com/vymalo/another-agentic-platform/commit/f37cf2cd9c23fdd221dd0fb0197acce93955f3fe))
* free runner disk only when it is short, in one composite action ([#312](https://github.com/vymalo/another-agentic-platform/issues/312)) ([83b8178](https://github.com/vymalo/another-agentic-platform/commit/83b817837eca1732b2d18088e37a7568f8963686))
* **operator:** tests with nextest; refactor(domain): validate.rs as a module folder ([#315](https://github.com/vymalo/another-agentic-platform/issues/315)) ([fbb56d9](https://github.com/vymalo/another-agentic-platform/commit/fbb56d929fa8516ce6feaa6cf3146b5a8bc3254a))


### Chores

* **deploy:** bump operator and api to sha-1cf2ec4 ([4556040](https://github.com/vymalo/another-agentic-platform/commit/45560403adae06e049fdb8af3f7ff67cd5ce23d0))
* **deploy:** bump operator and api to sha-3afc75c ([cb85f3b](https://github.com/vymalo/another-agentic-platform/commit/cb85f3b7df111442e412a7a655500cd8bf4f9efe))
* **deploy:** bump operator and api to sha-422bb7d ([928d00a](https://github.com/vymalo/another-agentic-platform/commit/928d00a926043e89d390a78ecfe1552ac4126b53))
* **deploy:** bump operator and api to sha-7fe40e1 ([0bd09d5](https://github.com/vymalo/another-agentic-platform/commit/0bd09d51dd6b0a2d4f829bde9400bd64be573a4f))
* **deploy:** bump operator and api to sha-83b8178 ([f8f65e3](https://github.com/vymalo/another-agentic-platform/commit/f8f65e3fc9e25a3bf7ca209df9979aee8c1d4b71))
* **deploy:** bump operator and api to sha-910cbf9 ([994ee4e](https://github.com/vymalo/another-agentic-platform/commit/994ee4ef7aff6b6a6095d27165b8ebe0b9b56f90))
* **deploy:** bump operator and api to sha-b87aa0c ([05d44d5](https://github.com/vymalo/another-agentic-platform/commit/05d44d5484a694af61a6c02dd9d2f35f8174262e))
* **deploy:** bump operator and api to sha-c2331c1 ([d4b3ae6](https://github.com/vymalo/another-agentic-platform/commit/d4b3ae651ec137ee8c0790984c78378656e89e3f))
* **deploy:** bump operator and api to sha-ea85b64 ([9209219](https://github.com/vymalo/another-agentic-platform/commit/920921912375dc68c1cb8cf5d3e275abba4b81ad))

## [0.9.2](https://github.com/vymalo/another-agentic-platform/compare/v0.9.1...v0.9.2) (2026-12-06)


### Bug Fixes

* **build:** Cargo.lock holds the workspace version ([#298](https://github.com/vymalo/another-agentic-platform/issues/298)) ([d2339be](https://github.com/vymalo/another-agentic-platform/commit/d2339be57006548befa3d23eae6f996b3f6e2b0a))

## [0.9.1](https://github.com/vymalo/another-agentic-platform/compare/v0.9.0...v0.9.1) (2026-12-06)


### Bug Fixes

* **api:** the committed CRDs are what crdgen writes ([#296](https://github.com/vymalo/another-agentic-platform/issues/296)) ([abb7fd8](https://github.com/vymalo/another-agentic-platform/commit/abb7fd860657f45ac329e82775ac2c36db1efe3a))

## [0.9.0](https://github.com/vymalo/another-agentic-platform/compare/v0.8.1...v0.9.0) (2026-12-06)


### Features

* **api:** audienceTokens, the projected token of the agent's own account for an audience of the PKI ([#294](https://github.com/vymalo/another-agentic-platform/issues/294)) ([a4bfcfc](https://github.com/vymalo/another-agentic-platform/commit/a4bfcfc67b7b17d94687b80dd9434c0c04e2e169))

## [0.8.1](https://github.com/vymalo/another-agentic-platform/compare/v0.8.0...v0.8.1) (2026-12-06)


### Bug Fixes

* **domain:** leave MODEL_ALIASES_FILE to the agent when the operator writes no profile file ([#292](https://github.com/vymalo/another-agentic-platform/issues/292)) ([3175294](https://github.com/vymalo/another-agentic-platform/commit/3175294f60cc919d97f04e58b5f3a43cba5d992f))


### Chores

* **deploy:** bump operator and api to sha-6c24c63 ([bccf66d](https://github.com/vymalo/another-agentic-platform/commit/bccf66d013e07abe3a6db290a2def5ac85f54a93))

## [0.8.0](https://github.com/vymalo/another-agentic-platform/compare/v0.7.0...v0.8.0) (2026-12-06)


### Features

* **api:** folder-agent access tier, upload limit and model profiles from a ModelEndpoint ([#289](https://github.com/vymalo/another-agentic-platform/issues/289)) ([7dd7689](https://github.com/vymalo/another-agentic-platform/commit/7dd76890facc6060127cbce7e8129ba60ed39eda))
* **runtime-kubernetes:** spread a Deployment of more than one replica over the nodes and give it a PodDisruptionBudget ([#291](https://github.com/vymalo/another-agentic-platform/issues/291)) ([9db5745](https://github.com/vymalo/another-agentic-platform/commit/9db574504b7e0c3bc9aef18de8cceacf0fa9b020))


### Chores

* **deploy:** bump operator and api to sha-7dd7689 ([59ea145](https://github.com/vymalo/another-agentic-platform/commit/59ea145f5ec8580a4ae398e5f40911264d4124c9))

## [0.7.0](https://github.com/vymalo/another-agentic-platform/compare/v0.6.1...v0.7.0) (2026-12-06)


### Features

* **api:** secretEnv on AgentConfig, variables whose value is a Secret key ([#288](https://github.com/vymalo/another-agentic-platform/issues/288)) ([259a518](https://github.com/vymalo/another-agentic-platform/commit/259a518207d1f00a360764f268f8aa3aa304c1e9))
* **api:** typed worker settings, device sign-in, A2A push and the signed card (parity [#72](https://github.com/vymalo/another-agentic-platform/issues/72) [#75](https://github.com/vymalo/another-agentic-platform/issues/75)) ([#285](https://github.com/vymalo/another-agentic-platform/issues/285)) ([e473a57](https://github.com/vymalo/another-agentic-platform/commit/e473a579e67082cdd5ab3c3864da75dc1b7d21cd))
* MCP when and files, repository image prefixes, and the references file (parity [#73](https://github.com/vymalo/another-agentic-platform/issues/73) [#74](https://github.com/vymalo/another-agentic-platform/issues/74) [#76](https://github.com/vymalo/another-agentic-platform/issues/76)) ([#284](https://github.com/vymalo/another-agentic-platform/issues/284)) ([d41f245](https://github.com/vymalo/another-agentic-platform/commit/d41f245d91c39dbbf64cc339c0ae7e05aa4869e5))


### Bug Fixes

* **tests:** the repository-image render checks read the policy and settings as rendered ([#287](https://github.com/vymalo/another-agentic-platform/issues/287)) ([aa7db8c](https://github.com/vymalo/another-agentic-platform/commit/aa7db8c1fe28debfd39880d03de09ed446ef366b))


### Chores

* **deploy:** bump operator and api to sha-adbe088 ([9d82af2](https://github.com/vymalo/another-agentic-platform/commit/9d82af22ed91e5504eac93d0bf28b6dd6e627089))

## [0.6.1](https://github.com/vymalo/another-agentic-platform/compare/v0.6.0...v0.6.1) (2026-12-03)


### Documentation

* a public roadmap of this repository's own work ([#281](https://github.com/vymalo/another-agentic-platform/issues/281)) ([324e110](https://github.com/vymalo/another-agentic-platform/commit/324e110ad909712d5f165f93f8611d11fd3ac846))
* fix the links into another-adam-rs that its docs revamp broke ([#283](https://github.com/vymalo/another-agentic-platform/issues/283)) ([6921437](https://github.com/vymalo/another-agentic-platform/commit/6921437ffec92cae62b082c285dea2c2c155c70f))
* move the long-form architecture out and keep a small arc42 (revamp, pair 1) ([#278](https://github.com/vymalo/another-agentic-platform/issues/278)) ([07f9ce6](https://github.com/vymalo/another-agentic-platform/commit/07f9ce684b4cb4f28d144fc66cae375257d09245))
* split the last pages over 2,400 words and change what reads them (revamp, pair 3) ([#282](https://github.com/vymalo/another-agentic-platform/issues/282)) ([08fe73e](https://github.com/vymalo/another-agentic-platform/commit/08fe73e02c8633109d57308745a71b787deb62a8))
* split the long READMEs of the crates and the end-to-end tests (revamp, pair 2) ([#279](https://github.com/vymalo/another-agentic-platform/issues/279)) ([bfc935f](https://github.com/vymalo/another-agentic-platform/commit/bfc935ff8984a96624fb9d00aa7ee12c9ad7df89))


### Build System

* pin the local toolchain in mise.toml ([#277](https://github.com/vymalo/another-agentic-platform/issues/277)) ([75e2429](https://github.com/vymalo/another-agentic-platform/commit/75e2429c0dcd960f6b5b51ea6c58d53b3c8ae025))


### Chores

* **deploy:** bump operator and api to sha-07f9ce6 ([cd42f6d](https://github.com/vymalo/another-agentic-platform/commit/cd42f6d17048e5b50a2949e56c85ab5b31edcd32))
* **deploy:** bump operator and api to sha-08fe73e ([b47bdb8](https://github.com/vymalo/another-agentic-platform/commit/b47bdb8ffb3db070c9f115bd150a9adc8ac69809))
* **deploy:** bump operator and api to sha-2d061f4 ([cb0a61f](https://github.com/vymalo/another-agentic-platform/commit/cb0a61ffd9d25a48400104a42307e29ba7766b0a))
* **deploy:** bump operator and api to sha-bfc935f ([bb94fd0](https://github.com/vymalo/another-agentic-platform/commit/bb94fd0967febd57ea61560af46492d42d841bc6))

## [0.6.0](https://github.com/vymalo/another-agentic-platform/compare/v0.5.0...v0.6.0) (2026-12-01)


### Features

* **api:** serve a public API catalogue at /.well-known/api-catalog ([#275](https://github.com/vymalo/another-agentic-platform/issues/275)) ([0af1c49](https://github.com/vymalo/another-agentic-platform/commit/0af1c4901da65984f504336b28269954f321c157))
* **operator:** log as JSON by default, with log.format to choose ([#273](https://github.com/vymalo/another-agentic-platform/issues/273)) ([b5e229d](https://github.com/vymalo/another-agentic-platform/commit/b5e229d0552afb31fdd0b214167fdf5f9f781400))


### Bug Fixes

* **api:** decode the catalogue path guard and fix the default status link ([#276](https://github.com/vymalo/another-agentic-platform/issues/276)) ([ed661bc](https://github.com/vymalo/another-agentic-platform/commit/ed661bcd2a98937af66db2a31e69be3e74778f04))


### Chores

* **deploy:** bump operator and api to sha-b5e229d ([ad34f41](https://github.com/vymalo/another-agentic-platform/commit/ad34f41d0043846563b7f84c85854349648f323c))
* **deploy:** bump operator and api to sha-d89f1c1 ([1f82cb5](https://github.com/vymalo/another-agentic-platform/commit/1f82cb5819b4f05e19fb44797b5521ef509e98c2))

## [0.5.0](https://github.com/vymalo/another-agentic-platform/compare/v0.4.0...v0.5.0) (2026-11-30)


### Features

* **operator:** add model.auth so an agent can run in injector mode ([#272](https://github.com/vymalo/another-agentic-platform/issues/272)) ([7038d1c](https://github.com/vymalo/another-agentic-platform/commit/7038d1ccdb4d1bfdaa321336bfb5d8540f8e703e))
* **operator:** render adam.yaml and mount it at /etc/adam/adam.yaml ([#270](https://github.com/vymalo/another-agentic-platform/issues/270)) ([53c3896](https://github.com/vymalo/another-agentic-platform/commit/53c3896b0afaf8999ae84c47e21f1777991890d7))


### Chores

* **deploy:** bump operator and api to sha-53c3896 ([fde467c](https://github.com/vymalo/another-agentic-platform/commit/fde467cbaecf6359f9f8abf5e0a2280ea73ed96f))
* **deploy:** bump operator and api to sha-753bf9f ([a44e0ea](https://github.com/vymalo/another-agentic-platform/commit/a44e0ea8c2a9117aa5bc86cb15929d6e46a9f165))

## [0.4.0](https://github.com/vymalo/another-agentic-platform/compare/v0.3.0...v0.4.0) (2026-11-29)


### Features

* **operator:** the deployment's signing settings, refused when half-set (ANR-1656, AD-063 G2) ([#258](https://github.com/vymalo/another-agentic-platform/issues/258)) ([86bec78](https://github.com/vymalo/another-agentic-platform/commit/86bec78e8009e389dad380b3425d684d08e859b8))
* **ports:** the audience token a run's signer presents to the broker (ANR-1656, AD-063 G1) ([#257](https://github.com/vymalo/another-agentic-platform/issues/257)) ([6caf486](https://github.com/vymalo/another-agentic-platform/commit/6caf48676e689d18c855342721866e987a22b7ce))


### Bug Fixes

* **operator:** check the whole image reference in the signing pin, not only its tag (ANR-1656 P1) ([#265](https://github.com/vymalo/another-agentic-platform/issues/265)) ([2d4ffc3](https://github.com/vymalo/another-agentic-platform/commit/2d4ffc342c24a350a84991a2cc583980034148a8))
* **operator:** defaults.agentImage is held to the chart's pin, one shape (ANR-1700) ([#263](https://github.com/vymalo/another-agentic-platform/issues/263)) ([e0b79ce](https://github.com/vymalo/another-agentic-platform/commit/e0b79cec612910d240214a4f205f4ac152c99147))
* **operator:** refuse a signing block that names only its resources, and pin its image (ANR-1656 review) ([#259](https://github.com/vymalo/another-agentic-platform/issues/259)) ([94adbbe](https://github.com/vymalo/another-agentic-platform/commit/94adbbedc2184ed65325beb7bae7d4bbbf8a8dc3))


### Performance

* **controller:** the meter's two pod lists run at once (ANR-1672 P4) ([#262](https://github.com/vymalo/another-agentic-platform/issues/262)) ([102df15](https://github.com/vymalo/another-agentic-platform/commit/102df157ab333ecb71c6da19c69f3c80135fe564))


### Refactoring

* no std::sync primitive anywhere, only tokio::sync (AD-081) ([#260](https://github.com/vymalo/another-agentic-platform/issues/260)) ([3d16f5b](https://github.com/vymalo/another-agentic-platform/commit/3d16f5bde05ba3ca83123fd82719ceca2e4598e0))


### Documentation

* adopt AA-SSDLC in the agent guide ([#267](https://github.com/vymalo/another-agentic-platform/issues/267)) ([6d16c21](https://github.com/vymalo/another-agentic-platform/commit/6d16c2146b279e644aad230991add83b42843db6))
* **architecture:** accept P-042 as AD-082 ([#269](https://github.com/vymalo/another-agentic-platform/issues/269)) ([9d15ffa](https://github.com/vymalo/another-agentic-platform/commit/9d15ffa96220216ca2eed947d99f109574901644))
* **contributing:** say which checks the changes job turns on (ANR-1684) ([4fc70cd](https://github.com/vymalo/another-agentic-platform/commit/4fc70cdc6446e667970c657d77147c223fb9669e))
* **operator:** an empty access.allowFrom admits every pod, and the words now say so (ANR-1658) ([#256](https://github.com/vymalo/another-agentic-platform/issues/256)) ([0a4a9a8](https://github.com/vymalo/another-agentic-platform/commit/0a4a9a80bdfd56acc4de59eba7c0336150893737))
* restructure the docs by AA-SSDLC ([#268](https://github.com/vymalo/another-agentic-platform/issues/268)) ([0cf7715](https://github.com/vymalo/another-agentic-platform/commit/0cf7715e0cc928edf550f97d4ce50a5807b63105))


### Build System

* **deps:** move the lock within semver, and hold kube until its licence is decided (ANR-1625) ([4ad95aa](https://github.com/vymalo/another-agentic-platform/commit/4ad95aafaaf384394146b226ba934af89ab30651))


### Continuous Integration

* one changes job decides which heavy jobs run (ANR-1684) ([9812efe](https://github.com/vymalo/another-agentic-platform/commit/9812efe2b12b1e973bcfe69621b6f3c0389fc8cd))


### Chores

* **deny:** ignore RUSTSEC-2026-0620 for curve25519-dalek 4.1.3 ([#266](https://github.com/vymalo/another-agentic-platform/issues/266)) ([bf4e0d6](https://github.com/vymalo/another-agentic-platform/commit/bf4e0d669488415b9b306033eb6e26b7c8c6f54b))
* **deploy:** bump operator and api to sha-0a4a9a8 ([984f77a](https://github.com/vymalo/another-agentic-platform/commit/984f77ac3217d43a8eb903cb745e42231574bfa4))
* **deploy:** bump operator and api to sha-2d4ffc3 ([f213b51](https://github.com/vymalo/another-agentic-platform/commit/f213b512c728e31b645b6c980c6e3f3bee71f97b))
* **deploy:** bump operator and api to sha-2e72c42 ([98d9982](https://github.com/vymalo/another-agentic-platform/commit/98d9982eb0f5c2e198796039a95c53724cafdc74))
* **deploy:** bump operator and api to sha-4ad95aa ([b057b64](https://github.com/vymalo/another-agentic-platform/commit/b057b6409fb737b27a5f9ff0188e4a9e410a3fa5))
* **deploy:** bump operator and api to sha-6caf486 ([d01a8c8](https://github.com/vymalo/another-agentic-platform/commit/d01a8c8378cad024d595b94c0713a84d59376092))
* **deploy:** bump operator and api to sha-86bec78 ([a3b0ccd](https://github.com/vymalo/another-agentic-platform/commit/a3b0ccd1dd846e2c19dc75eae9ce3079e5ca6f7e))

## [0.3.0](https://github.com/vymalo/another-agentic-platform/compare/v0.2.0...v0.3.0) (2026-11-29)


### ⚠ BREAKING CHANGES

* **api:** the Platform API takes everything from its file (ANR-970) ([#196](https://github.com/vymalo/another-agentic-platform/issues/196))

### Features

* **api:** a read-only owner permission for the staff service (ANR-1118, AD-072) ([#153](https://github.com/vymalo/another-agentic-platform/issues/153)) ([427bffc](https://github.com/vymalo/another-agentic-platform/commit/427bffcc5eaa1699e9b5dd4afa2ac58a57069ca2))
* **api:** a workload certificate lives about a day, and a longer one is warned about (ANR-1374) ([#203](https://github.com/vymalo/another-agentic-platform/issues/203)) ([e2c6aaf](https://github.com/vymalo/another-agentic-platform/commit/e2c6aaf082e6eb6fd4ec71978b248cfd9f0b618d))
* **api:** check the workload PKI CRL, and fail closed when it cannot ([8c9c472](https://github.com/vymalo/another-agentic-platform/commit/8c9c472e2c3aff65162796c7530a54ef054722df))
* **api:** spec.scaling.activityProbe, the probe an agent declares (ANR-1177 slice 2) ([#220](https://github.com/vymalo/another-agentic-platform/issues/220)) ([a250fdc](https://github.com/vymalo/another-agentic-platform/commit/a250fdcd064b233e7251403d85268ae57d80ec09))
* **api:** the Platform API takes everything from its file (ANR-970) ([#196](https://github.com/vymalo/another-agentic-platform/issues/196)) ([e718426](https://github.com/vymalo/another-agentic-platform/commit/e718426e4edd91b7e43b1fb495035f6e0a195748))
* **auth:** the WorkloadIdentity port and the DNS-SAN mode (ANR-1482) ([#235](https://github.com/vymalo/another-agentic-platform/issues/235)) ([c5f4174](https://github.com/vymalo/another-agentic-platform/commit/c5f4174aacfad706915a3c84017edf8c6c0ca62c))
* **bin:** HOST and PORT fill the listener a client dials (ANR-1564) ([#251](https://github.com/vymalo/another-agentic-platform/issues/251)) ([f30c720](https://github.com/vymalo/another-agentic-platform/commit/f30c720475b0e3c7bbd22dc8472778dc9ed853ae))
* **chart:** api.autoscaling, an HPA that owns the API's count (ANR-1553) ([#241](https://github.com/vymalo/another-agentic-platform/issues/241)) ([889d44d](https://github.com/vymalo/another-agentic-platform/commit/889d44dc102a4a74a841a21d770267a6ae475538))
* **chart:** the dashboards as Grafana operator objects (ANR-1547) ([#242](https://github.com/vymalo/another-agentic-platform/issues/242)) ([13523b7](https://github.com/vymalo/another-agentic-platform/commit/13523b7a4cfae7a4256f15745aaf221b6ebf93b5))
* **controller:** a missing referent has its own reason (ANR-1159) ([b73f1ad](https://github.com/vymalo/another-agentic-platform/commit/b73f1ad2df68e47d0081d91a2191e22595dfae72))
* **controller:** the idle loop asks a declared activityProbe (ANR-1509, ANR-1177 slice 3) ([#236](https://github.com/vymalo/another-agentic-platform/issues/236)) ([880bd83](https://github.com/vymalo/another-agentic-platform/commit/880bd83b2b093eef278f6dd24fd3f7e173aec275))
* **controller:** the leader transitions and run pods quota gauges, with their panels (ANR-1551, AD-080) ([#245](https://github.com/vymalo/another-agentic-platform/issues/245)) ([8678575](https://github.com/vymalo/another-agentic-platform/commit/867857558fed1fb68f1f7ab875ea0c4e31b918bf))
* **controller:** the operator wake path, sleep stored in status.sleep (ANR-1067, AD-058 P3a-1) ([#138](https://github.com/vymalo/another-agentic-platform/issues/138)) ([02f6210](https://github.com/vymalo/another-agentic-platform/commit/02f621096638343a8f1eb9fb303931a3e00efba1))
* **controller:** the Service switch around a sleeping agent (ANR-1182, AD-058 P3a-2) ([#219](https://github.com/vymalo/another-agentic-platform/issues/219)) ([187bc6b](https://github.com/vymalo/another-agentic-platform/commit/187bc6b7081a7682557f60c97685b0a75bc47206))
* **controller:** the tool probe's outcome is a series (ANR-1520) ([54a46a0](https://github.com/vymalo/another-agentic-platform/commit/54a46a0491e3743d8988801a06ac36aade99fe6c))
* **crd:** release channels on AgentService, and status.revisions (ANR-965) ([f8638a9](https://github.com/vymalo/another-agentic-platform/commit/f8638a906e3504ac7b5bfb313721bc37ca696e32))
* **dashboards:** the operator and API dashboards as code (ANR-1423) ([#218](https://github.com/vymalo/another-agentic-platform/issues/218)) ([eeac8b8](https://github.com/vymalo/another-agentic-platform/commit/eeac8b87a5b61d36e9bd3b1847c962b737896146))
* **domain:** render an adam agent's activity listener, reachable by the operator only (ANR-1030a, AD-058) ([#141](https://github.com/vymalo/another-agentic-platform/issues/141)) ([39e911e](https://github.com/vymalo/another-agentic-platform/commit/39e911eb70c625a5a30f9ce3e9707c2a3757ef76))
* **e2e:** a kind end-to-end of the pod-minute meter (ANR-1447) ([#229](https://github.com/vymalo/another-agentic-platform/issues/229)) ([4967ddc](https://github.com/vymalo/another-agentic-platform/commit/4967ddccb9bc6bfbd3724f6cce6afac432ddd8fa))
* **forms:** leave the activator's transient wake-at out of the YAML export (ANR-1352) ([#179](https://github.com/vymalo/another-agentic-platform/issues/179)) ([5247617](https://github.com/vymalo/another-agentic-platform/commit/5247617a0b8642e21aba3518e763239ad2c27b5b))
* **meter:** attribute an agent pod by its owner chain ([9f6730e](https://github.com/vymalo/another-agentic-platform/commit/9f6730e9477a33494ec748b2d894a6fa1edcdd26))
* **metering:** export the sink's counters and let the chart trust a private CA (ANR-1194) ([#217](https://github.com/vymalo/another-agentic-platform/issues/217)) ([0710f92](https://github.com/vymalo/another-agentic-platform/commit/0710f92119707bf91a7ad4a09f2f3767f49f51fe))
* **meter:** persist a vanished pod's facts as tombstones in a ConfigMap (ANR-1198) ([#140](https://github.com/vymalo/another-agentic-platform/issues/140)) ([59666cd](https://github.com/vymalo/another-agentic-platform/commit/59666cdee709b6e1c2716acfb0815ae0b759d869))
* **meter:** track the collector's acknowledgements of pod-minute events (ANR-1151, part 1) ([#139](https://github.com/vymalo/another-agentic-platform/issues/139)) ([275a01c](https://github.com/vymalo/another-agentic-platform/commit/275a01c8289cd9107605e278104ef3e15389eada))
* **operator:** wire the activity source so an idle adam agent can sleep (ANR-1030b, AD-058) ([#145](https://github.com/vymalo/another-agentic-platform/issues/145)) ([7488199](https://github.com/vymalo/another-agentic-platform/commit/74881995a7948b1a29429c984562c8b7f1074643))
* **operator:** wire the pod-minute meter into operator run, with the broker's account source and the chart (ANR-1103) ([#137](https://github.com/vymalo/another-agentic-platform/issues/137)) ([cb66d28](https://github.com/vymalo/another-agentic-platform/commit/cb66d28786a9b788eacfcbfdb31c76917a9e8d75))
* **release:** publish aapctl's signed binaries and its Homebrew formula ([51e31bc](https://github.com/vymalo/another-agentic-platform/commit/51e31bc9b4382a628c2387d1c6586d1feb05ef4b))
* **run-pods:** move the parity goldens and the pins to adam-rs b5d1c7e ([b75b2e6](https://github.com/vymalo/another-agentic-platform/commit/b75b2e6f97ce8da0d5d40809e200946984a67ab8))
* **tokens:** re-read a rotated token instead of restarting the operator (ANR-1192) ([#223](https://github.com/vymalo/another-agentic-platform/issues/223)) ([61afba3](https://github.com/vymalo/another-agentic-platform/commit/61afba3113204d3f7f0d3cf6b5d56318739b42e5))
* **usage:** an agent pod's account from its AgentService (ANR-1100) ([#152](https://github.com/vymalo/another-agentic-platform/issues/152)) ([25fe854](https://github.com/vymalo/another-agentic-platform/commit/25fe854e04396952f6b1bb9124304d0a454613e0))


### Bug Fixes

* **activity:** a typed refusal and a closed cause for the poll warn (ANR-1303) ([#180](https://github.com/vymalo/another-agentic-platform/issues/180)) ([433e6b4](https://github.com/vymalo/another-agentic-platform/commit/433e6b4b5ab649ea48018460c8b863800230db44))
* **auth-workload:** the lifetime test names the fixture's identity (ANR-1374 follow-up) ([#226](https://github.com/vymalo/another-agentic-platform/issues/226)) ([f0b29bf](https://github.com/vymalo/another-agentic-platform/commit/f0b29bf957449ca259c3929b5a271355228bb741))
* **auth:** the clippy lints and the missing trait import that left main red (ANR-1482) ([#237](https://github.com/vymalo/another-agentic-platform/issues/237)) ([328db29](https://github.com/vymalo/another-agentic-platform/commit/328db2904cdff63df8d929da339fab06bf787697))
* **chart:** a null api.autoscaling is off, not a nil pointer (ANR-1559) ([#243](https://github.com/vymalo/another-agentic-platform/issues/243)) ([a348a95](https://github.com/vymalo/another-agentic-platform/commit/a348a955c4e68ed4fd5b2021c4febd48a4111b0e))
* **chart:** a null in a block the templates need is refused by name (ANR-1560) ([#244](https://github.com/vymalo/another-agentic-platform/issues/244)) ([1988332](https://github.com/vymalo/another-agentic-platform/commit/19883326a4235efc6c48662550cb9a898d90baa5))
* **chart:** name the values that make the tool probe fit the pass (ANR-1080) ([#149](https://github.com/vymalo/another-agentic-platform/issues/149)) ([3f36186](https://github.com/vymalo/another-agentic-platform/commit/3f3618613a90dccdd9e06ca2919cd9b3689930d5))
* **chart:** one rule for every list of NetworkPolicy peers (ANR-1339) ([#186](https://github.com/vymalo/another-agentic-platform/issues/186)) ([0dd4968](https://github.com/vymalo/another-agentic-platform/commit/0dd4968d4edab55081ef95300667ecbc29034324))
* **chart:** refuse a namespaceSelector that selects every namespace (ANR-1191) ([#174](https://github.com/vymalo/another-agentic-platform/issues/174)) ([1a36acd](https://github.com/vymalo/another-agentic-platform/commit/1a36acd18eab55715cc15b288d67425324fe088a))
* **chart:** refuse a tuning or leaderElection value the file cannot hold ([176fa33](https://github.com/vymalo/another-agentic-platform/commit/176fa338ea5d9f7a33a3bd92eb9b84eb21cd93d8))
* **chart:** regenerate the dashboards golden for the two new panels (ANR-1551) ([#246](https://github.com/vymalo/another-agentic-platform/issues/246)) ([25766f2](https://github.com/vymalo/another-agentic-platform/commit/25766f20c06b735e2cab8532c0fb4027d6b757f1))
* **ci:** quote the docs-site step name YAML read as a mapping ([#172](https://github.com/vymalo/another-agentic-platform/issues/172)) ([6d3a2d3](https://github.com/vymalo/another-agentic-platform/commit/6d3a2d343367ef5fa8c3b0693b5b120e3790f938))
* **ci:** read each skip guard as one construct, folds included (ANR-1323 review) ([#175](https://github.com/vymalo/another-agentic-platform/issues/175)) ([f5f9e99](https://github.com/vymalo/another-agentic-platform/commit/f5f9e99b78e91b29043ab523fc241fa5377bb6c1))
* **ci:** the guard tests unset CDPATH instead of SC1007's false positive (ANR-1323, ANR-1326) ([#185](https://github.com/vymalo/another-agentic-platform/issues/185)) ([88f9e86](https://github.com/vymalo/another-agentic-platform/commit/88f9e8673327880c5ee731a895efa7d965e65da7))
* **ci:** the skip-guard check scans .yaml workflows too (ANR-1323 review) ([#173](https://github.com/vymalo/another-agentic-platform/issues/173)) ([3132796](https://github.com/vymalo/another-agentic-platform/commit/3132796554b5872891fcc38c72d0f2b210cd6a97))
* **controller:** a demoted replica clears the quota gauge at once (ANR-1551 review) ([#247](https://github.com/vymalo/another-agentic-platform/issues/247)) ([0ea0c80](https://github.com/vymalo/another-agentic-platform/commit/0ea0c80015d9da3f51ceaf92754cf077d2da0f30))
* **controller:** a mark dropped before its claim writes no record (ANR-1199) ([#178](https://github.com/vymalo/another-agentic-platform/issues/178)) ([0919986](https://github.com/vymalo/another-agentic-platform/commit/09199864062104e41d6fefb5a28bd4b31d656129))
* **controller:** the meter knows a run pod by its run-id annotation, not its hash label (ANR-1160) ([#135](https://github.com/vymalo/another-agentic-platform/issues/135)) ([d483ab6](https://github.com/vymalo/another-agentic-platform/commit/d483ab6718b400020c8162059ef9c668a549c155))
* **docs-check:** a tilde fence is code, and a URL is not a path:line (ANR-1362) ([#194](https://github.com/vymalo/another-agentic-platform/issues/194)) ([b6b177d](https://github.com/vymalo/another-agentic-platform/commit/b6b177df04a9a11e16e778d05a50e5c9ac65ae8c))
* **docs:** config.ts reads DEFAULT_BASE instead of writing the base twice (ANR-1389) ([#209](https://github.com/vymalo/another-agentic-platform/issues/209)) ([882c14f](https://github.com/vymalo/another-agentic-platform/commit/882c14f77292b24f29ecfa4b5197d7e55acbf1e9))
* **docs:** escape a CRD table cell once and walk a map beside fixed fields (ANR-1391) ([#210](https://github.com/vymalo/another-agentic-platform/issues/210)) ([5ff85fc](https://github.com/vymalo/another-agentic-platform/commit/5ff85fcd75944a9668d9cee6170dc46005b44a7e))
* **docs:** indented code is code to the checker, the renderer retries, and STRUCTURE.md says what this site has (ANR-1085 review) ([#197](https://github.com/vymalo/another-agentic-platform/issues/197)) ([fa00367](https://github.com/vymalo/another-agentic-platform/commit/fa00367cc509da15e37bb45794b3b4e2d8aaa882))
* **docs:** the checker's tab stop is CommonMark's, so its column matches the renderer's (ANR-1085 review) ([#201](https://github.com/vymalo/another-agentic-platform/issues/201)) ([f86b61d](https://github.com/vymalo/another-agentic-platform/commit/f86b61dada88e61fe6f73ebb05bba2ee7dc238cc))
* **domain:** a key a toleration or a nodeAffinity does not have is refused (ANR-1357) ([#191](https://github.com/vymalo/another-agentic-platform/issues/191)) ([782c889](https://github.com/vymalo/another-agentic-platform/commit/782c88977a0cb9993d8af4a5b582976b4fed42d6))
* **domain:** a key an egress rule does not have is refused, not dropped (ANR-1356) ([#187](https://github.com/vymalo/another-agentic-platform/issues/187)) ([bbe69e8](https://github.com/vymalo/another-agentic-platform/commit/bbe69e844e6bf85b5be04ac3e102a6f558340354))
* **domain:** a run pod's egress refuses a selector that selects everything, and a port entry with no port (ANR-1355) ([#202](https://github.com/vymalo/another-agentic-platform/issues/202)) ([ecc2cc2](https://github.com/vymalo/another-agentic-platform/commit/ecc2cc2dd0ca7b71babfcac34506e48e581567a5))
* **domain:** an egress rule needs a to, and no range may be a /0 (ANR-1353) ([#182](https://github.com/vymalo/another-agentic-platform/issues/182)) ([f04f04c](https://github.com/vymalo/another-agentic-platform/commit/f04f04c93c11a15508a69143ca1bbc0bdb6e3cea))
* **e2e:** assert the card's own name, not the old pin's Coder ([ddd360c](https://github.com/vymalo/another-agentic-platform/commit/ddd360c8f660ed8df4b7d4fbb2d581c772fae3e9))
* **forms:** the export suite passes and can run on its own (ANR-1352 review) ([#206](https://github.com/vymalo/another-agentic-platform/issues/206)) ([47798b9](https://github.com/vymalo/another-agentic-platform/commit/47798b9568565cd8574637dbb4a7dad0b9f6e72f))
* **meter:** read the AgentService's uid before billing it ([79e7ff0](https://github.com/vymalo/another-agentic-platform/commit/79e7ff0c7cb04445e215855d60337a566c0f8d76))
* **objects:** a wake-at written during a save is not a change (ANR-1183) ([#176](https://github.com/vymalo/another-agentic-platform/issues/176)) ([e2ed4c7](https://github.com/vymalo/another-agentic-platform/commit/e2ed4c7062294346bda7ba94aede1056eb494ece))
* **operator, trace:** clear the warnings that make clippy -D warnings red (ANR-1192 follow-up) ([#228](https://github.com/vymalo/another-agentic-platform/issues/228)) ([32d6fe6](https://github.com/vymalo/another-agentic-platform/commit/32d6fe6003678b858469c37951f4356c2ba33179))
* **tokens:** stamp the inode, and the last read-once sentence (ANR-1192 review follow-up) ([#227](https://github.com/vymalo/another-agentic-platform/issues/227)) ([d3a7bdf](https://github.com/vymalo/another-agentic-platform/commit/d3a7bdff191d6e95edaa6b8499108f6273104fc3))
* **usage:** drop the duplicate import block that broke cargo test on main (ANR-1190 follow-up) ([#221](https://github.com/vymalo/another-agentic-platform/issues/221)) ([b2fa501](https://github.com/vymalo/another-agentic-platform/commit/b2fa5019278423a2c712e68f48e8ad13eb20ec18))


### Refactoring

* **deps:** workspace dependencies for the shared crates, and cargo-deny in CI ([#249](https://github.com/vymalo/another-agentic-platform/issues/249)) ([588f514](https://github.com/vymalo/another-agentic-platform/commit/588f5145d4f9e8e6bea39ce5b0f7dce3ed8d7655))


### Documentation

* a Concepts page first under Architecture, and an honest README status (ANR-934) ([#168](https://github.com/vymalo/another-agentic-platform/issues/168)) ([3a2c7e0](https://github.com/vymalo/another-agentic-platform/commit/3a2c7e09a8ee7277cb96d7f2a2f615d41d97ca36))
* a Writing docs page, and Contributing links the roadmap and the docs rules (ANR-936) ([#170](https://github.com/vymalo/another-agentic-platform/issues/170)) ([59b7f7c](https://github.com/vymalo/another-agentic-platform/commit/59b7f7ce4160db21c8e0197be201293fe02d9cd8))
* AD-059 accepted, with §10a's four questions answered (ANR-960) ([#156](https://github.com/vymalo/another-agentic-platform/issues/156)) ([628c5a7](https://github.com/vymalo/another-agentic-platform/commit/628c5a7ff781b0f48e675501bacd5cccab656dd7))
* **adr:** AD-063 gains the run-certificate names, contract v1 and the issuer choice (ANR-1307) ([#159](https://github.com/vymalo/another-agentic-platform/issues/159)) ([c22cd06](https://github.com/vymalo/another-agentic-platform/commit/c22cd06e57207c3d70081744d690257a61973d01))
* **api:** a null for an optional field is pruned, and must not be guarded ([4150b93](https://github.com/vymalo/another-agentic-platform/commit/4150b93a8b128de2cbe9f83d399ab039ac027da7))
* **architecture:** §59b's cluster facts move to the agent page (ANR-1380) ([#208](https://github.com/vymalo/another-agentic-platform/issues/208)) ([d3b2cc7](https://github.com/vymalo/another-agentic-platform/commit/d3b2cc74f3ca3f891fd6370773d6e94182cd6a39))
* **architecture:** §59c's increment records move to the agent page (ANR-1379) ([#205](https://github.com/vymalo/another-agentic-platform/issues/205)) ([d48bc00](https://github.com/vymalo/another-agentic-platform/commit/d48bc00ac9bef57a985a141b0438375b7f9ee672))
* **architecture:** §60a's K8 note says the Events step has since passed (ANR-1393) ([#211](https://github.com/vymalo/another-agentic-platform/issues/211)) ([e41d6d5](https://github.com/vymalo/another-agentic-platform/commit/e41d6d5528dae35babacee201b633be35ad46d28))
* **architecture:** §60a's slice records move to the agent page (ANR-1378) ([#204](https://github.com/vymalo/another-agentic-platform/issues/204)) ([cbcfc6e](https://github.com/vymalo/another-agentic-platform/commit/cbcfc6e2a009ef81788f15ce51615e44848ba1d6))
* **architecture:** §60b carries the three RFC verifications the split left unmarked (ANR-1381 review) ([#215](https://github.com/vymalo/another-agentic-platform/issues/215)) ([af8f057](https://github.com/vymalo/another-agentic-platform/commit/af8f057754175fe9221bf6019d560b62d90bfb4c))
* **architecture:** §60b's proofs move to the agent page (ANR-1381) ([#207](https://github.com/vymalo/another-agentic-platform/issues/207)) ([d62caca](https://github.com/vymalo/another-agentic-platform/commit/d62caca4560195cb6ea6bd11567b5e65e02b1ab8))
* **architecture:** the build records and inline proofs of §59a move to its agent page (ANR-1343) ([#193](https://github.com/vymalo/another-agentic-platform/issues/193)) ([14e8390](https://github.com/vymalo/another-agentic-platform/commit/14e8390bb58dc01027d74291d49ea6f32834221c))
* **architecture:** the control-plane page leaves stillMixed (ANR-1367) ([#212](https://github.com/vymalo/another-agentic-platform/issues/212)) ([c034cc0](https://github.com/vymalo/another-agentic-platform/commit/c034cc0bed0b44ae8e0682bb2e41009a068ade9e))
* **architecture:** the facts §60a stands on move to its agent page (ANR-1366) ([#195](https://github.com/vymalo/another-agentic-platform/issues/195)) ([388397c](https://github.com/vymalo/another-agentic-platform/commit/388397c475e1cdf88b068737d8ae309f506db0f0))
* **chart:** the workload permissions comment names both grantable permissions (ANR-1118 review) ([#177](https://github.com/vymalo/another-agentic-platform/issues/177)) ([389bd64](https://github.com/vymalo/another-agentic-platform/commit/389bd641c6026292fff3794b537d1190d98c90dc))
* **crds:** regenerate the AgentService reference for spec.release and status.revisions (ANR-965 follow-up) ([#222](https://github.com/vymalo/another-agentic-platform/issues/222)) ([6cf8958](https://github.com/vymalo/another-agentic-platform/commit/6cf895862214e7c4049afd0cbbea5ea6a56bce22))
* **deploy:** generate the activity bearer in the cluster and push it (ANR-1318) ([#166](https://github.com/vymalo/another-agentic-platform/issues/166)) ([965d7b4](https://github.com/vymalo/another-agentic-platform/commit/965d7b4d8c86f9e3877131e37aa950db28caf10e))
* **deploy:** the install section follows the chart, and the run-pod facts match the code (ANR-1073) ([#163](https://github.com/vymalo/another-agentic-platform/issues/163)) ([2284765](https://github.com/vymalo/another-agentic-platform/commit/2284765f2b4b31fa8e36edda8c51892d78d772d2))
* **deploy:** the probe settings are keys of the operator's file, not variables (ANR-1325) ([#164](https://github.com/vymalo/another-agentic-platform/issues/164)) ([baadfe2](https://github.com/vymalo/another-agentic-platform/commit/baadfe21abae3c1d9561a1c11325f3ef92b1761a))
* **extensions:** the activity/v1 contract and AD-075 (ANR-1417) ([#216](https://github.com/vymalo/another-agentic-platform/issues/216)) ([46ade54](https://github.com/vymalo/another-agentic-platform/commit/46ade549b6405857020e6abdb3b2ef2f010274c3))
* **get-started:** four more walk-throughs, from a folder agent to a tool server (ANR-1202) ([#142](https://github.com/vymalo/another-agentic-platform/issues/142)) ([1ecba53](https://github.com/vymalo/another-agentic-platform/commit/1ecba5304db699ed8533eca7234ea11c8244c24a))
* **guides:** the run records leave the pages for people, and the checker refuses a dated mark (ANR-1361) ([#199](https://github.com/vymalo/another-agentic-platform/issues/199)) ([5800766](https://github.com/vymalo/another-agentic-platform/commit/58007664b91efdfbb79be8afd92fb8cc8e883408))
* **meter:** a chain that cannot be read is held, not counted ([18d4a8f](https://github.com/vymalo/another-agentic-platform/commit/18d4a8f10f21c66864fb4500b90c0bab8336d909))
* **observability:** the leader's transitions and the run pods' quota are our gauges (ANR-1538, AD-080) ([#240](https://github.com/vymalo/another-agentic-platform/issues/240)) ([efcb497](https://github.com/vymalo/another-agentic-platform/commit/efcb497e0f08f8b5b7fa3f523b01053cef6379bc))
* **observability:** the metrics transport is a collector scrape (ANR-1479) ([#232](https://github.com/vymalo/another-agentic-platform/issues/232)) ([21a1114](https://github.com/vymalo/another-agentic-platform/commit/21a1114acb712ad1240c07b16a5aa4e58a55e317))
* one revision-history table again, in date order (ANR-1354) ([#181](https://github.com/vymalo/another-agentic-platform/issues/181)) ([1fe5485](https://github.com/vymalo/another-agentic-platform/commit/1fe5485f49a5a55405fa7b9e28a203e0dae13464))
* **operate:** logs are read by a collector, not exported (ANR-1521) ([#238](https://github.com/vymalo/another-agentic-platform/issues/238)) ([346820d](https://github.com/vymalo/another-agentic-platform/commit/346820d3d669035ec66718308d9c779749517708))
* **security:** workload identity in three modes, with OpenBao as the issuer (ANR-1082, AD-077) ([#231](https://github.com/vymalo/another-agentic-platform/issues/231)) ([8124bb1](https://github.com/vymalo/another-agentic-platform/commit/8124bb1c2dbd527494ede9e821a5c70a2d2727d2))
* separate the docs for people from the docs for agents (ANR-1002, AD-074) ([#190](https://github.com/vymalo/another-agentic-platform/issues/190)) ([c54ff9d](https://github.com/vymalo/another-agentic-platform/commit/c54ff9d212c5a10cb6a6cea9fe8118d9c6569943))
* **site:** one page per CRD kind and the aapctl reference (ANR-935) ([#171](https://github.com/vymalo/another-agentic-platform/issues/171)) ([3cc2543](https://github.com/vymalo/another-agentic-platform/commit/3cc2543af02d17b454c8db7af60f7b1bb77108ba))
* **site:** render the Platform API with vitepress-openapi (ANR-930) ([#167](https://github.com/vymalo/another-agentic-platform/issues/167)) ([0460eb1](https://github.com/vymalo/another-agentic-platform/commit/0460eb1dbece91bc2fcf56e67207aba06ad77861))
* **site:** STRUCTURE.md v3, the wider sidebar, the in-depth block and the status icons (ANR-1085) ([#160](https://github.com/vymalo/another-agentic-platform/issues/160)) ([7f05efe](https://github.com/vymalo/another-agentic-platform/commit/7f05efef1fda40c2874bfa0f2f40c5c62ff1a424))
* the §60a links name AD-073's anchor, not AD-072's (ANR-1341) ([#165](https://github.com/vymalo/another-agentic-platform/issues/165)) ([3ef9637](https://github.com/vymalo/another-agentic-platform/commit/3ef96377bb36929599e9a0efdf96a1ada11b4236))
* the operator's telemetry is its file, and the controller lists all fifteen series (ANR-1077) ([#157](https://github.com/vymalo/another-agentic-platform/issues/157)) ([4ee3527](https://github.com/vymalo/another-agentic-platform/commit/4ee3527653241bcfa1c0ca419a56b6c67235417c))


### Tests

* **api:** reserve three distinct ports, and say why a start failed (ANR-1065) ([#189](https://github.com/vymalo/another-agentic-platform/issues/189)) ([2f8159c](https://github.com/vymalo/another-agentic-platform/commit/2f8159cac5160467f9fd5c3ca2776f9587b44e6b))
* **cli:** the two-command refresh test starts the second after the first wrote (ANR-1064) ([#188](https://github.com/vymalo/another-agentic-platform/issues/188)) ([7bf5279](https://github.com/vymalo/another-agentic-platform/commit/7bf52795783a3e7af001db8bde36ee6c204a8fe5))
* **e2e:** the sleep and wake path with the real coder (ANR-763 P4a) ([8f2ff77](https://github.com/vymalo/another-agentic-platform/commit/8f2ff7764cffe6e8bbe301ffeada40ebb9c565cf))
* **operator:** compose the meter and flush its sink on the way out (ANR-1193) ([#183](https://github.com/vymalo/another-agentic-platform/issues/183)) ([a6c248e](https://github.com/vymalo/another-agentic-platform/commit/a6c248e432b6b7228e15085762691d3a97b00e0b))
* **operator:** serialise the cluster suite's start and retry only a taken port (ANR-1363) ([#200](https://github.com/vymalo/another-agentic-platform/issues/200)) ([d0eb095](https://github.com/vymalo/another-agentic-platform/commit/d0eb095c5b550fa3f1ee30d9c65b059c453d5ade))
* **operator:** three distinct ports for the operator child (ANR-1358) ([#192](https://github.com/vymalo/another-agentic-platform/issues/192)) ([45be7b2](https://github.com/vymalo/another-agentic-platform/commit/45be7b28bc84ce7f3cc15b38baa4e3d46bc7e3e6))
* **platform-api:** the 403 matrix compares permissions whole, not as prefixes (ANR-1118) ([#184](https://github.com/vymalo/another-agentic-platform/issues/184)) ([f02f36f](https://github.com/vymalo/another-agentic-platform/commit/f02f36fe9d15efadfb8b7d6f515d10c6ca75dab1))
* **usage:** the AccountSource conformance suite, and the broker and the fake pass it (ANR-1190) ([#214](https://github.com/vymalo/another-agentic-platform/issues/214)) ([d432aab](https://github.com/vymalo/another-agentic-platform/commit/d432aab6c5b0da89704f65357f3b889c70a0209f))


### Build System

* **docker:** static musl on distroless/static for the operator and the API (ANR-1174) ([#225](https://github.com/vymalo/another-agentic-platform/issues/225)) ([ffd14a7](https://github.com/vymalo/another-agentic-platform/commit/ffd14a75140f43b4b3e65b339da7a0b57a3d9d3b))
* internal crates come from the root workspace ([#253](https://github.com/vymalo/another-agentic-platform/issues/253)) ([aa61077](https://github.com/vymalo/another-agentic-platform/commit/aa61077be52676613a77d3de98d95f71a4ef7521))


### Continuous Integration

* cancel only a closed pull request's own pull_request and push runs ([#252](https://github.com/vymalo/another-agentic-platform/issues/252)) ([42d885d](https://github.com/vymalo/another-agentic-platform/commit/42d885d5ea87b1bbbbc30df5ba4e9c88ec80399f))
* cancel stale runs on a newer push, a merge or a deleted branch ([#155](https://github.com/vymalo/another-agentic-platform/issues/155)) ([7117d46](https://github.com/vymalo/another-agentic-platform/commit/7117d4690ee87f36db07f1b9ef14814f43435002))
* fail when a release-PR skip guard drifts from the other 25 (ANR-1323) ([#151](https://github.com/vymalo/another-agentic-platform/issues/151)) ([37dc2e7](https://github.com/vymalo/another-agentic-platform/commit/37dc2e7cfb227b198b1d6d12dcea426862f8a3bd))
* **release:** give the release commit's operator-image run a group of its own (ANR-1196, AD-070) ([#144](https://github.com/vymalo/another-agentic-platform/issues/144)) ([db85dcd](https://github.com/vymalo/another-agentic-platform/commit/db85dcd741bdcb2701086aeec0997c6cc025b4b1))
* **release:** refuse a release branch whose top commit is not release-please's (ANR-1326) ([#148](https://github.com/vymalo/another-agentic-platform/issues/148)) ([5441bb6](https://github.com/vymalo/another-agentic-platform/commit/5441bb69ffb8ffa90ea6e23215f9350e0ddbc4a8))
* skip the release PR's jobs only for the release App's bot (ANR-1302) ([#147](https://github.com/vymalo/another-agentic-platform/issues/147)) ([249c85b](https://github.com/vymalo/another-agentic-platform/commit/249c85b3ff2a35ac4132f07584c857cc17cef801))
* the release-please PR skips the heavy jobs, and governance cancels its older run (ANR-1206) ([#143](https://github.com/vymalo/another-agentic-platform/issues/143)) ([2e367cf](https://github.com/vymalo/another-agentic-platform/commit/2e367cf247c2afdfebcb8d3429be3b79f283b9fc))


### Chores

* **deploy:** bump operator and api to sha-0ea0c80 ([b3f637f](https://github.com/vymalo/another-agentic-platform/commit/b3f637f31858370679dc63d76a1606bf4f711e18))
* **deploy:** bump operator and api to sha-25766f2 ([16f5297](https://github.com/vymalo/another-agentic-platform/commit/16f5297f629442c414751e362010155acce2d45d))
* **deploy:** bump operator and api to sha-4967ddc ([a31c47d](https://github.com/vymalo/another-agentic-platform/commit/a31c47d674c3cc8e20dce9ccd765f5394eb2809f))
* **deploy:** bump operator and api to sha-54a46a0 ([50d03ff](https://github.com/vymalo/another-agentic-platform/commit/50d03ff8cd5301b7ac8c27f2acb0af4e5beee0c8))
* **deploy:** bump operator and api to sha-880bd83 ([ba619d5](https://github.com/vymalo/another-agentic-platform/commit/ba619d57f10ebabbca7ab3065bb79f26150f4e06))
* **deploy:** bump operator and api to sha-8c9c472 ([07076dc](https://github.com/vymalo/another-agentic-platform/commit/07076dcc3d1eb15e353456de5898a05c4b7243c7))
* **deploy:** bump operator and api to sha-8f2ff77 ([439bb81](https://github.com/vymalo/another-agentic-platform/commit/439bb81b1d16e3d7e61fd9574717f15913550aac))
* **deploy:** bump operator and api to sha-a250fdc ([e2c1883](https://github.com/vymalo/another-agentic-platform/commit/e2c18837ef8c0f48e737ffc6573c3eaa3dacaab5))
* **deploy:** bump operator and api to sha-d264559 ([05cf2eb](https://github.com/vymalo/another-agentic-platform/commit/05cf2eb0701af6bf399c770aca3d1a822a9d4ad0))
* tokio's features at the workspace entry, not in 25 members (ANR-1599, ANR-1601) ([#250](https://github.com/vymalo/another-agentic-platform/issues/250)) ([330f222](https://github.com/vymalo/another-agentic-platform/commit/330f222ff985369ef07dd6bc4af802b46cb6bb11))

## [0.2.0](https://github.com/vymalo/another-agentic-platform/compare/v0.1.0...v0.2.0) (2026-11-27)


### Features

* **usage:** aap-usage-otlp, the sink that sends pod-minutes to the collector as OTLP logs ([#127](https://github.com/vymalo/another-agentic-platform/issues/127)) ([fa4815e](https://github.com/vymalo/another-agentic-platform/commit/fa4815e4e048a8cbf48aa2b047ae0bdfbdc3f227))


### Tests

* **e2e:** an empty code from a failed exec is no answer either, so the registry wait keeps waiting ([#133](https://github.com/vymalo/another-agentic-platform/issues/133)) ([34d5eef](https://github.com/vymalo/another-agentic-platform/commit/34d5eef3fab8d8826f194ee8a5f3ef8bc44acd67))
* **e2e:** wait for the registry to answer before the first probe, and print the code a check got ([#130](https://github.com/vymalo/another-agentic-platform/issues/130)) ([016598d](https://github.com/vymalo/another-agentic-platform/commit/016598d6f24650bca3e01b771693b9cafaaaac5d))
* **usage-otlp:** wait for the sink's counters; docs: CLAUDE.md names release-pin.sh ([#132](https://github.com/vymalo/another-agentic-platform/issues/132)) ([d3cca03](https://github.com/vymalo/another-agentic-platform/commit/d3cca033962eaed2f7dc6d201524fa5b76cbad9b))


### Continuous Integration

* **release:** release PRs carry the governance template's sections (AD-070) ([#134](https://github.com/vymalo/another-agentic-platform/issues/134)) ([15a63e3](https://github.com/vymalo/another-agentic-platform/commit/15a63e3dedbab878005d2a195bce898ca5bc53a9))
* **release:** release-please, and signed versioned operator and API images and OCI charts on a v* tag (AD-070) ([#129](https://github.com/vymalo/another-agentic-platform/issues/129)) ([798ea14](https://github.com/vymalo/another-agentic-platform/commit/798ea149a4b433a262ee14d68b6d79c882ff1b3f))


### Chores

* **deploy:** bump operator and api to sha-016598d ([386c962](https://github.com/vymalo/another-agentic-platform/commit/386c962670f46338819535bdc5c6ea36fa6c1fca))
* **deploy:** bump operator and api to sha-798ea14 ([ea2ea69](https://github.com/vymalo/another-agentic-platform/commit/ea2ea69fcb56500e6fe0d7feea18da1e2f3f974e))
* **deploy:** bump operator and api to sha-fa4815e ([a2dd4f8](https://github.com/vymalo/another-agentic-platform/commit/a2dd4f80dafd376cc217a8818efcd45b71719f3b))
