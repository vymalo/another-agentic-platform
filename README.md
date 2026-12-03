# another-agentic-platform

A Kubernetes-native platform for running **durable, versioned, independently
addressable AI agent services on disposable compute**.


## Install `aapctl`

`aapctl` is the platform's command line, published with each release at the same version as the operator and the Platform API
(it ships in no image). macOS (Apple Silicon and Intel) and Linux (arm64 and x86_64, static) are provided; Windows is not.

```sh
brew install --formula vymalo/tap/aapctl
aapctl --version
```

Or take the tarball of the platform from [the releases](https://github.com/vymalo/another-agentic-platform/releases), check it
against `SHA256SUMS`, and verify who built it:

```sh
base=https://github.com/vymalo/another-agentic-platform/releases/download/v0.2.0
asset=aapctl_0.2.0_linux_x86_64.tar.gz
curl -fsSLO "$base/$asset" -O "$base/$asset.bundle" -O "$base/SHA256SUMS"
cosign verify-blob "$asset" \
  --bundle "$asset.bundle" \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  --certificate-identity-regexp '^https://github\.com/vymalo/another-agentic-platform/\.github/workflows/release\.yml@refs/tags/v'
gh attestation verify "$asset" -R vymalo/another-agentic-platform
```

[Install `aapctl`](docs/guides/install-aapctl.md) has the whole recipe, what a re-run signs with, and what is not provided.

## Documents

The documentation site: <https://vymalo.github.io/another-agentic-platform/> (built from `docs/`, see `docs/.vitepress/STRUCTURE.md`).

| Document | What it covers |
|---|---|
| [Architecture](docs/architecture/README.md) | The full design in 12 topic files: overview, domain model, interfaces, workflows, runtime, environments & storage, tools, security, operations, control plane & CRDs, decisions, summary |
| [MVP](docs/mvp.md) | The v0 cut (scenarios A–C, plus D for free) and build order |
| [Release-channels A2A extension](docs/extensions/release-channels-v1.md) | How any A2A client discovers and selects an agent's channels/revisions |
| [Agent registry](docs/extensions/agent-registry-v1.md) | How any client lists the fleet's A2A agents: a linkset of agent cards |
| [Platform API contract](docs/api/README.md) | The OpenAPI 3.1 document of the dashboard's API (`/v1`), generated from its table of routes and held equal to the router by tests, and a client recipe: authenticate, list, create with `If-None-Match: *`, replace and delete with `If-Match`, read status and Events, the error shape; `aapctl` is its second client |

## Roadmap and contributing

- **Roadmap:** the product roadmap to launch, with every open piece of work as an issue, is
  [`ROADMAP.md` in another-agentic-system](https://github.com/vymalo/another-agentic-system/blob/main/ROADMAP.md).
- **Contributing:** [`CONTRIBUTING.md`](CONTRIBUTING.md).
- **Security:** report a vulnerability privately, as [`SECURITY.md`](SECURITY.md) says.

## License

[MIT](LICENSE). Vendored agent skills keep their own licenses; see
[third-party-notices.md](third-party-notices.md).
