# aap-auth-workload

The Platform API's `ClientAuthenticator` for a **workload certificate** (AD-065, ANR-1010; ANR-1482, AD-077).

The orchestrator calls the Platform API over mutual TLS with a leaf from the OpenBao PKI, under a role
of its own (`platform-caller`). The leaf's **identity** is read through the
[`WorkloadIdentity`](https://github.com/vymalo/another-agentic-platform/blob/main/crates/ports/src/workload_identity.rs)
port (AD-077 decision 5): three modes, three adapters behind it, no mode in any signature.

- **Mode 1 (DNS SAN, AD-077, ANR-1482).** A workload is named by **exactly one DNS SAN** of
  the shape `<serviceaccount>.<namespace>.svc`, lower-cased. The CN is **never** the identity
  (AD-077 decision 3). The adapter is `aap_auth_workload::DnsSanIdentity`.
- **Mode 2 (URI SAN, AD-065, AD-068).** The certificate's URI SAN, exactly. The original
  `ClientAuthenticator` reads it inline; an adapter behind `WorkloadIdentity` would be a
  future ANR-1482 follow-up, so the inline code is left alone.
- **Mode 3 (SPIRE SVID).** A future adapter. Not built.


## What it checks, and the word it says

| Check | `InvalidCertificate` |
|---|---|
| the certificate parses | `Malformed` |
| it chains to the configured CA bundle | `BadChain` |
| its extended key usage names client authentication, **and the extension is present** (`webpki`'s check is required-if-present, so the extension is required by hand) | `WrongUse` |
| it is inside its validity window | `Expired` |
| it carries an identity the [`WorkloadIdentity`] adapter accepts: `NoIdentity` (no usable SAN — no DNS SAN in mode 1, no URI SAN in mode 2, no SAN at all), `UnknownIdentity` (one SAN the table does not name, or two or more SANs of either kind) | `NoIdentity`, `UnknownIdentity` |

**Only `platform:agents.own` and `platform:agents.read.owner` are grantable this way** (AD-072: the
orchestrator holds both, the staff service only the read-only one). A permission outside that set is
refused when the configuration is loaded, not when a request arrives.

## The configuration block

The `WorkloadClients` block carries an identity mode (AD-077, ANR-1482) and a list of clients:

```yaml
workloadClientsMode: uriSan                    # uriSan (default) | dnsSan | spiffe (reserved)
workloadClients:
  - spiffeId: spiffe://another/ns/another-agents/sa/orchestrator
    permissions:
      - platform:agents.own
      - platform:agents.read.owner
  - dnsSan: orchestrator.agents.svc            # in mode dnsSan only
    permissions:
      - platform:agents.own
```

`workloadClientsMode` is `uriSan` by default for backward compatibility with mode-2 configurations;
the `dnsSan` mode of AD-077 (ANR-1482) names a workload by its DNS SAN of the shape
`<serviceaccount>.<namespace>.svc`, lower-cased, and never by the CN (AD-077 decision 3). The
`trustDomain` is required for `uriSan` (the SPIFFE id carries it; AD-077 decision 4) and empty
for `dnsSan`. In the API's file `workloadClients` is the **list** (with `workloadListener`,
ANR-1011); the crate's `WorkloadClients { mode, clients, max_leaf_lifetime_secs }` is the same as a
type, and a wrong-mode field on a client (a `spiffeId` in `dnsSan`, a `dnsSan` in `uriSan`) is
refused at load.

**The lifetime is a warning, never a refusal** (ANR-1374). `max_leaf_lifetime_secs` (the API's `workloadListener.maxLeafLifetimeSecs`, absent: off) makes `authenticate` log **one** line per process — the lifetime and the maximum, never the identity — the first time an **accepted** leaf lives longer (`notAfter - notBefore`). A workload certificate should live about 24 h: until the CRL lands (ANR-1373), its lifetime is the whole revocation story. It is checked after every refusal, so a leaf the listener turns away cannot spend the one warning.

`WorkloadClients` denies unknown fields. An empty identity, an identity named twice and a permission that
is outside those two is refused by `WorkloadAuth::new`, which also refuses a bundle that is not
PEM or holds no CA.

## Using it

```rust
let auth = WorkloadAuth::new(&std::fs::read_to_string("ca.pem")?, &clients)?;
let principal = auth.authenticate(Some(&certificate)).await?;
```

The TLS listener that hands it the peer's certificate is ANR-1011's; this crate does no I/O, reads no
file and holds no key.

## Tests

`cargo test -p aap-auth-workload` runs both conformance suites:

- `aap_ports::client_authenticator_conformance!` against a **checked-in test CA** and its leaves
  (`tests/fixtures/`, generated once by `tests/fixtures/generate.sh`): a valid leaf, one mapped to no
  permissions, an unknown identity, a leaf with **no** extended key usage, one with a DNS SAN and no URI
  SAN, one with two URI SANs, another CA, a server-authentication leaf and an expired one. Each refusal has
  a single cause, and the suite checks that no error carries the certificate or its identity.
- `aap_ports::workload_identity_conformance!` against `DnsSanIdentity` (mode 1, AD-077, ANR-1482):
  the DNS SAN `<sa>.<ns>.svc` names the workload, the CN alone is refused (AD-077 decision 3), a wrong-shape
  DNS SAN is refused as `NoIdentity`, two DNS SANs are refused as `Ambiguous`, a DNS + URI SAN pair is
  refused as `Ambiguous` (mode 2's URI SAN is not allowed to silently win), a wildcard is refused, the
  upper-case variant normalises to the lower-cased subject, garbage bytes are `Malformed`, and an unknown
  DNS SAN is `UnknownIdentity`.

Two crate tests go beyond the suites: an identity mapped to no permissions holds nothing, and the
**configured** bundle decides (the accepted leaf is refused when the authenticator trusts the other CA).

## A chain through an intermediate

The peer's intermediates travel with the leaf (`aap_ports::Certificate::with_intermediates`, at most `MAX_INTERMEDIATES`; the trait is unchanged) and
are given to `webpki` **as untrusted help to build the path**: trust is the configured bundle's alone. A bundle that holds the root accepts
root -> intermediate -> leaf; a leaf without its intermediate, and an intermediate of another CA, are `BadChain`. The suite's two opt-in cases
(`through_an_intermediate`, `through_a_foreign_intermediate`) run here against a root minted by the testkit (`TestPki::intermediate`) beside the
checked-in CA.

## The listener, and what is still not built

- **The mutual-TLS listener and the composition root** are ANR-1011 (AD-068): `bin/api/src/mtls.rs` hands each request the
  peer's certificate and `aap_platform_api::workload_router` serves the owner routes behind this authenticator. This crate
  stays pure: no listener, no file read, no key.
- **The CRL check** the workload-certificate decision asks for (fetched at most 2 h ago, fail closed when it cannot be read) is **still not
  built**: it needs a source to fetch from, which the deployment has not named. Until it is, a revoked certificate is refused
  only when it expires, so keep the leaf's lifetime short.

## The `testkit` feature

`aap_auth_workload::testkit` (feature `testkit`, in no image) mints a CA and leaves **with** private keys at run time
(`TestPki`, `LeafSpec`, `Leaf`, on `rcgen` with `ring`). The checked-in fixtures have no key, so they cannot complete a TLS
handshake; the socket tests of `bin/api` use this instead. `parse_bundle` reads a PEM bundle into DER in the one way the
authenticator and the TLS verifier both use.
