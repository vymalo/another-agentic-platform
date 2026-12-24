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
| the deployment's revocation list names it, or the list cannot say that it does not (a list past its bound is `Unavailable`, not this) | `Revoked` |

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

**The lifetime is a warning, never a refusal** (ANR-1374). `max_leaf_lifetime_secs` (the API's `workloadListener.maxLeafLifetimeSecs`, absent: off) makes `authenticate` log **one** line per process — the lifetime and the maximum, never the identity — the first time an **accepted** leaf lives longer (`notAfter - notBefore`). A workload certificate should live about 24 h; the revocation list (ANR-1373, below) is what ends one early. It is checked after every refusal, so a leaf the listener turns away cannot spend the one warning.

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
  (`tests/fixtures/`, generated once by `cargo xtask golden auth-fixtures`). One leaf is valid. One is mapped to
  no permissions, and one has an unknown identity. One has **no** extended key usage. One has a DNS SAN and no
  URI SAN, and one has two URI SANs. The last three are from another CA, for server authentication, and expired. Each refusal has
  a single cause, and the suite checks that no error carries the certificate or its identity.
- `aap_ports::workload_identity_conformance!` against `DnsSanIdentity` (mode 1, AD-077, ANR-1482):
  the DNS SAN `<sa>.<ns>.svc` names the workload, the CN alone is refused (AD-077 decision 3), a wrong-shape
  DNS SAN is refused as `NoIdentity`, two DNS SANs are refused as `Ambiguous`, a DNS + URI SAN pair is
  refused as `Ambiguous` (mode 2's URI SAN is not allowed to silently win), a wildcard is refused, the
  upper-case variant normalises to the lower-cased subject, garbage bytes are `Malformed`, and an unknown
  DNS SAN is `UnknownIdentity`.

Two crate tests go beyond the suites: an identity mapped to no permissions holds nothing, and the
**configured** bundle decides (the accepted leaf is refused when the authenticator trusts the other CA).

`tests/crl.rs` (ANR-1373) holds the revocation store without a socket: a list never read and one past its bound are unusable; a
fresh list is adopted and served; a list of another CA, one that is not a CRL and one past its `nextUpdate` are not adopted and
leave the list in use alone; a bound of zero makes every list stale at once.

## A chain through an intermediate

The peer's intermediates travel with the leaf (`aap_ports::Certificate::with_intermediates`, at most `MAX_INTERMEDIATES`; the trait is unchanged) and
are given to `webpki` **as untrusted help to build the path**: trust is the configured bundle's alone. A bundle that holds the root accepts
root -> intermediate -> leaf; a leaf without its intermediate, and an intermediate of another CA, are `BadChain`. The suite's two opt-in cases
(`through_an_intermediate`, `through_a_foreign_intermediate`) run here against a root minted by the testkit (`TestPki::intermediate`) beside the
checked-in CA.

## The revocation list (ANR-1373)

The deployment may name the workload PKI's CRL (`workloadListener.crlUrl`). `crl::CrlStore` holds the last list that was **adopted**
and `authenticate` checks every certificate against it, at **chain depth**: a listed leaf **or intermediate** is `Revoked`, and so
is a certificate the list cannot be asked about (`UnknownStatusPolicy::Deny`).

Three rules make it fail closed, and they are the whole design:

1. **A list that was never read, or is older than the bound, refuses every certificate.** The bound is a port (`crl::CrlAgePolicy`,
   the deployment's `crlMaxAgeSecs`, 2 h by default) and the clock is the caller's. The refusal is `ClientAuthError::Unavailable`
   (`503`), never `Invalid` (`401`): a workload whose good certificate was called bad would be redeployed for nothing.
2. **A fetched list is adopted only when this trust can use it**: it parses, its issuer is a CA of the configured bundle, its
   signature verifies with that CA's key, and its `nextUpdate` is ahead. A list that fails any of these leaves the one in use alone;
   a fetch that fails is not an outage until the held list ages out.
3. **No certificate, serial or subject is held in a message or a log line**: the store holds the CRL's DER (public), the time it was
   adopted and the trusted issuers' subject and key. `CrlUnusable` and `CrlRejected` are closed words.

The crate still does no I/O: the fetch loop is `bin/api/src/crl.rs` (reqwest), and it shares the one store with the authenticator.
The testkit mints CRLs with `rcgen` (`TestPki::crl`, `crl_serials`), so the socket tests revoke a leaf and an intermediate and make a
list stale without a checked-in CRL.

## The listener, and what is still not built

- **The mutual-TLS listener and the composition root** are ANR-1011 (AD-068): `bin/api/src/mtls.rs` hands each request the
  peer's certificate and `aap_platform_api::workload_router` serves the owner routes behind this authenticator. This crate
  stays pure: no listener, no file read, no key.
- **The fetch loop is the API's** (ANR-1373): the deployment names the URL, and the API reads it every `crlRefreshSecs`. The PKI
  that issues the list is the deployment's, not this crate's.

## The `testkit` feature

`aap_auth_workload::testkit` (feature `testkit`, in no image) mints a CA and leaves **with** private keys at run time
(`TestPki`, `LeafSpec`, `Leaf`, on `rcgen` with `aws_lc_rs`). The checked-in fixtures have no key, so they cannot complete a TLS
handshake; the socket tests of `bin/api` use this instead. `parse_bundle` reads a PEM bundle into DER in the one way the
authenticator and the TLS verifier both use.
