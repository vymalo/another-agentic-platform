# Manage shared objects through the API

The Platform API serves four shared kinds the same way it serves models and tool servers. `aapctl` reads them from files.

## The routes

| Route | Kind | Write permission |
|---|---|---|
| `/v1/environments` | `AgentEnvironment` | `platform:environments.write` |
| `/v1/security-profiles` | `SecurityProfile` | `platform:securityprofiles.write` |
| `/v1/tool-universes` | `ToolUniverse` | `platform:tooluniverses.write` |
| `/v1/policies` | `AccessPolicy` | `platform:policies.write` |

Each has a list, a read, a create or replace with `PUT`, and a `DELETE`. A read needs `platform:agents.read`. A write needs its own permission, and none of the four forms holds a secret, so `platform:secrets.pick` is never asked.

Two permissions are in no default composite role: `platform:securityprofiles.write` and `platform:policies.write`. Give them to a person on purpose. Routes are served the same way and have their own page: [expose an agent on a hostname](expose-an-agent-on-a-hostname.md).

## Used by

Every answer lists the agents that name the object, in `usedBy`. A config names an environment, a profile or a universe. A service names a policy. A `DELETE` of an object that is named is a `409`. A universe that another universe extends counts as named, and the answer lists the extending universes.

## With `aapctl`

```sh
aapctl validate -f examples/environment.yaml
aapctl apply -f examples/tool-universes.yaml
aapctl get policies
```

`validate` judges each object alone. It checks a universe's chain among the files you give it. `apply` writes the form of each object and says `unchanged` when nothing differs. An object a form cannot say, such as a universe server with a header, is refused as YAML only.

`aapctl export` still reads agents only, because the API has no YAML route for the shared objects.

## Name one in an agent form

The agent form takes a name instead of the inline value. Each member is optional.

| Member | Leave out |
|---|---|
| `"environment": "coder-pods"` | `image` |
| `"securityProfile": "strict"` | nothing |
| `"toolUniverse": "review"` | `toolServers`, `allowInsecureHttp` |
| `"policy": "engineering-agents"` | `audience` |

The object must exist in the namespace, or the save is a `422` on that member. An environment also stands for the deployment's resources and volumes. A profile stands for its security context, and a universe for its GitHub MCP sidecar. Removing a name puts the deployment's defaults back.

Only `PUT /v1/agents/{name}` can add, change or remove a name, and it needs only agent write.

The owner route, `/v1/owners/{owner}/agents/{name}`, returns the names when you read. A save there cannot add or change one (`422`). It keeps a name you leave out or send back.

The dashboard has no picker for these members yet.
