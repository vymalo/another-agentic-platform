# another-agentic-platform

A Kubernetes-native platform for running **durable, versioned, independently
addressable AI agent services on disposable compute**.

The documentation site: <https://vymalo.github.io/another-agentic-platform/>.

## Install

`aapctl` is the platform's command line, published with each release at the same version as the operator and the Platform API
(it ships in no image). macOS (Apple Silicon and Intel) and Linux (arm64 and x86_64, static) are provided; Windows is not.

```sh
brew install --formula vymalo/tap/aapctl
aapctl --version
```

[Install `aapctl`](docs/guides/install-aapctl.md) has the whole recipe, what a re-run signs with, and what is not provided. It also shows how to check a release tarball against `SHA256SUMS` and verify who built it.

## Use it

`aapctl` judges an agent's documents offline, as the operator does, and prints what the operator would apply:

```sh
aapctl validate -f examples/coder.yaml
aapctl render -f examples/coder.yaml
```

To run the platform, start with [Get started](docs/get-started.md).

## How it works

- [Architecture](docs/architecture/README.md): the goals, the context, the building blocks, the decisions and the glossary.
- [Concepts](docs/concepts.md): the four kinds, the harnesses, the registry, run pods and the Platform API.
- [Release-channels A2A extension](docs/extensions/release-channels-v1.md): how any A2A client discovers and selects an agent's channels/revisions.
- [Agent registry](docs/extensions/agent-registry-v1.md): how any client lists the fleet's A2A agents: a linkset of agent cards.
- [Platform API contract](docs/api/README.md): the OpenAPI 3.1 document of the dashboard's API (`/v1`), and a client recipe.
- [Guides](docs/guides/index.md): deploy and operate the platform.

## Contributing · Security · License

- **Roadmap:** the product roadmap to launch, with every open piece of work as an issue, is
  [`ROADMAP.md` in another-agentic-system](https://github.com/vymalo/another-agentic-system/blob/main/ROADMAP.md).
- **Contributing:** [`CONTRIBUTING.md`](CONTRIBUTING.md).
- **Security:** report a vulnerability privately, as [`SECURITY.md`](SECURITY.md) says.

[MIT](LICENSE). Vendored agent skills keep their own licenses; see
[third-party-notices.md](third-party-notices.md).
