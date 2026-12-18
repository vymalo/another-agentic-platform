# Give each agent its own GitHub identity

A person can make a GitHub App that lives on their own account or organisation, and an agent then commits and opens pull requests as `<slug>[bot]`. The platform creates the App through GitHub's manifest flow, keeps the private key write-only, and records whose App it is. This page turns the flow on.

The key goes to OpenBao and is never read back by the platform. An ExternalSecret copies it into a Secret of the agent's namespace, and the coder mounts that Secret as a file. Every commit goes through GitHub's API, so GitHub shows it as Verified.

## What you need first

- The Platform API and the operator ([Install the CRDs and the operator](install.md)).
- An OpenBao with a KV v2 mount (`secret` here), and External Secrets with a store that reads from it.
- A public HTTPS address for the Platform API. GitHub redirects the person's browser back to `<publicUrl>/github-app/callback`.

## 1. Let the API write the key, and only write it

Create a policy that can create and update, and nothing else:

```hcl
path "secret/data/github-apps/*" { capabilities = ["create", "update"] }
```

Bind a Kubernetes auth role to the API's namespace and ServiceAccount, with that policy. The policy has no `read`, so a stolen API token cannot fetch a key. Give the ExternalSecret's store a second role that can `read` `secret/data/github-apps/+/key`. Give the orchestrator a role that can `read` `secret/data/github-apps/+/webhook` and nothing under `key`.

## 2. Configure the API

Put the section in `api.config` and mount a state key. The state key signs the `state` of a flow. It is at least 32 random bytes, in a Secret you make. Do not mount it under `/etc/aap-api`.

```yaml
api:
  githubApp:
    registry: true          # the right to keep the records in ConfigMaps of the API's namespace
  extraVolumes:
    - { name: github-app, secret: { secretName: aap-github-app-state } }
  extraVolumeMounts:
    - { name: github-app, mountPath: /etc/aap-api-github-app, readOnly: true }
  config:
    githubApp:
      publicUrl: https://platform.example.test
      stateKeyFile: /etc/aap-api-github-app/state-key
      openbao:
        addr: https://openbao.example.test
        kubernetes: { role: aap-github-app }
```

`bin/api/config.example.yaml` lists every key, including `tokenFile` for an OpenBao that renews a token for you, and `githubUrl` and `githubApiUrl` for GitHub Enterprise. The person's calls use the same bearer as `/v1`.

## 3. Let the operator find the App

Give the operator a token that holds one permission, `github-app:resolve`, and nothing else, and name the API in its file:

```yaml
githubApps:
  url: http://aap-api.agents.svc:8080
  tokenFile: /var/run/secrets/aap/github-apps/token
```

The operator reads the token at each question, so a rotated Secret needs no restart. The chart does not mount this token yet: add the volume yourself.

## 4. Ask for the identity in the config

```yaml
spec:
  harness:
    adam:
      coder:
        github:
          identity: {}
```

The operator takes the person from `spec.account` of the `AgentService` and the Kombi from its name. It finds that Kombi's own App, or else the person's, and fills `github.app` from the answer. A config cannot name another person's App. Without an account, or while the person has made no App, the agent is `ConfigInvalid` and says so.

The App's key is the key `private-key` of the Secret `github-app-<app id>` in the agent's namespace. Make it with an ExternalSecret that reads `secret/github-apps/<app id>/key`, property `private_key`. The chart does not make this ExternalSecret yet.

## 5. Let GitHub reach the orchestrator (optional)

Set `githubApp.hooksUrl` to the public origin of the hooks host, for example `https://hooks.example.test`. A new App then gets a webhook at `<hooksUrl>/github/apps/<hook>/webhook`. The `<hook>` is 128 random bits, minted when the flow starts. The platform writes the webhook secret at its own path, as the key `webhook_secret` of `secret/github-apps/<app id>/webhook`, and the private key at `secret/github-apps/<app id>/key`. It records the hook with the App, and the record's path is the webhook path only. The orchestrator finds both from the address: it asks `GET /github-apps/by-hook/<hook>` on the **workload listener**, with its client certificate (it must hold `platform:agents.own`, which a person never does). The answer is the record, ids and the path of the secrets, never a secret. The route is served only when `githubApp` is set and the workload listener is on. Without `hooksUrl` the App has no webhook.

## What a person does

1. `POST /github-app/manifest` with `{"scope": "person"}` or `{"scope": "kombi", "kombi": "<name>"}`, and optionally `"org"`. The answer holds the manifest and the GitHub address to post it to.
2. The person confirms on GitHub. GitHub redirects back and the platform stores the key.
3. `GET /github-app/install-url` gives the link to install the App on their repositories.

## Not covered

The platform does not receive the webhook: the orchestrator does. Neither OpenBao nor the ConfigMap registry has run against a real cluster here: the tests use a mock OpenBao and a fake registry.
