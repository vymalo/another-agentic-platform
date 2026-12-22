# How to accept DPoP tokens on the Platform API

Use this when a client's tokens are bound to its key, as the chat web and desktop clients' are. DPoP (RFC 9449) is off by default.

## Turn it on

Add the origins your clients call the API at:

```yaml
api:
  config:
    auth:
      dpop:
        publicOrigins:
          - https://api.example          # the API's own host
          - https://chat.example         # a web app that serves the API under /v1
```

A proof names the URL it was made for (`htu`). The API accepts one of `publicOrigins` followed by the path it received. It reads no forwarded header. So your edge must pass `/v1/...` on with the same path, and `Authorization` and `DPoP` unchanged.

List the web app's origin when the browser calls the API under `/v1` there. List the API's host when clients call it directly. A browser on another origin also needs `api.config.cors.allowedOrigins`.

`maxAgeSeconds` (60) and `futureSkewSeconds` (5) bound the proof's `iat`. The names are the orchestrator's `auth.dpop`, so give both the same values.

## What changes

- A bound token is sent as `Authorization: DPoP <token>` with one `DPoP` header. As a bearer it is refused.
- An unbound token still works as a bearer. With the `DPoP` scheme it is refused.
- A token bound to a certificate (`x5t#S256`) is refused.
- The mutual-TLS listener and `aapctl` sign-in do not change.
- The GitHub App routes (`/github-app/...`) still take a bearer only.

## Replay

Each replica remembers the proofs it has seen, in memory, for `maxAgeSeconds` plus `futureSkewSeconds` plus one second. The extra second is there because the clock is read in whole seconds. The API has no shared store. With more than one replica, a captured request can be sent once to each other replica within that window. It must be the same method and URL, with the same token. A restart forgets what was seen. Keep the window short, and keep tokens and proofs out of the edge's logs.

A replica remembers at most 100 000 proofs. Past that, DPoP requests get `503` until the oldest expire.

## When a request is refused

A `401` names the reason in `detail`. `WWW-Authenticate` says `invalid_dpop_proof` or `invalid_token`. For `another URL (htu)`, compare `publicOrigins` with the address in the client. For `too old` or `from the future`, check the clocks.
