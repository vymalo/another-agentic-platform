//! `Authenticator`: a bearer token to the person it belongs to (§60a, "Authorization").
//!
//! The Platform API is an OAuth 2 resource server: the request carries `Authorization: Bearer <JWT>`,
//! and the token says who the caller is and what they may do. This seam is the first half, *who and
//! which permissions*; the second half, whether a route admits them, is the router's and reads
//! [`Principal::holds`]. **The API checks individual permissions, never a role name** (AD-032): the
//! values of the roles claim are opaque strings here, and no type of this module compares one to a
//! role.

use std::collections::BTreeSet;
use std::fmt;
use std::future::Future;

use crate::{BoxError, Classify, ErrorClass};

/// A person (or a client) the Platform API has verified: the subject of the token and the values of its
/// roles claim, which are the person's permissions with the composite roles already expanded by the
/// issuer (AD-032).
///
/// The claim is kept **whole**: it also holds roles the dashboard does not care about
/// (`agent.use:coder-me`, `user`), and `GET /v1/me` filters it by a prefix
/// ([`with_prefix`](Self::with_prefix)). A set: a repeated value is one permission and the order means nothing.
/// It has no field for the token itself, so a log of a principal cannot hold a credential. There is no
/// `Default`: a principal is somebody a token proved, and an empty one would be an authenticated nobody.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Principal {
    subject: String,
    permissions: BTreeSet<String>,
}

impl Principal {
    /// A principal from the subject of a verified token and the values of its roles claim.
    pub fn new<I, S>(subject: impl Into<String>, permissions: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            subject: subject.into(),
            permissions: permissions.into_iter().map(Into::into).collect(),
        }
    }

    /// The `sub` of the token.
    pub fn subject(&self) -> &str {
        &self.subject
    }

    /// Whether the roles claim holds exactly `permission` (a byte-for-byte comparison, as the
    /// registry's consumer rule compares roles).
    pub fn holds(&self, permission: &str) -> bool {
        self.permissions.contains(permission)
    }

    /// Every value of the roles claim, in byte order.
    pub fn permissions(&self) -> impl Iterator<Item = &str> {
        self.permissions.iter().map(String::as_str)
    }

    /// The values that start with `prefix`, in byte order: `GET /v1/me` is those that start with
    /// `platform:`. An empty answer is a person who holds none, not an error.
    pub fn with_prefix<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = &'a str> {
        self.permissions().filter(move |p| p.starts_with(prefix))
    }
}

/// Why a token did not verify: **a closed set of words**, so that the reason of an error cannot be made of the
/// token, of a claim or of a header of it. The message of [`AuthError::Invalid`] reaches logs and the body of a
/// response, and a free-text reason would rely on every implementer remembering not to put a `kid` or an `iss` in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InvalidToken {
    /// Not a token of the shape the issuer signs: not three parts, not decodable, an algorithm that is not accepted.
    Malformed,
    /// The signature does not verify with the key the token names.
    BadSignature,
    /// The token names a key (`kid`) the issuer does not publish.
    UnknownKey,
    /// Past its `exp`, or before its `nbf`: outside the time the issuer gave it. The set has no word for "not
    /// valid yet", and the caller's remedy is the same: another token.
    Expired,
    /// The `iss` is not the issuer this API trusts.
    WrongIssuer,
    /// The `aud` does not name this API.
    WrongAudience,
    /// A claim the API needs (`sub`, `exp`) is not there.
    MissingClaim,
    /// The token carries a `cnf` claim: the issuer bound it to a key or a certificate. It is not taken as a plain
    /// bearer (AD-044), and a binding this API cannot check (a certificate) is not taken with a DPoP proof either.
    BoundToken,
}

impl InvalidToken {
    /// Every reason, for a test that has to see each.
    pub const ALL: [Self; 8] = [
        Self::Malformed,
        Self::BadSignature,
        Self::UnknownKey,
        Self::Expired,
        Self::WrongIssuer,
        Self::WrongAudience,
        Self::MissingClaim,
        Self::BoundToken,
    ];

    /// The word for a log and for the problem detail.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::BadSignature => "bad signature",
            Self::UnknownKey => "unknown key",
            Self::Expired => "expired",
            Self::WrongIssuer => "wrong issuer",
            Self::WrongAudience => "wrong audience",
            Self::MissingClaim => "missing claim",
            Self::BoundToken => "bound token",
        }
    }
}

impl fmt::Display for InvalidToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Why a DPoP proof (RFC 9449) was refused: a closed set of words, so that a reason holds nothing of the proof.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InvalidProof {
    /// There is not exactly one `DPoP` header.
    Count,
    /// Not a JWT of the shape of a proof: too long, not decodable, or a claim is missing or of the wrong type.
    Malformed,
    /// The header's `typ` is not `dpop+jwt`.
    Type,
    /// The `alg` is not `ES256` or `EdDSA` (`none`, HMAC and RSA are not).
    Algorithm,
    /// The header's `jwk` is missing, not a public key of the algorithm's kind, or holds private material.
    Key,
    /// The signature does not verify with the proof's own key, or the claims are malformed.
    Signature,
    /// `htm` is not the request's method.
    Method,
    /// `htu` is not a configured public origin followed by the request's path.
    Url,
    /// `iat` is older than allowed.
    TooOld,
    /// `iat` is further ahead than allowed.
    FromFuture,
    /// `jti` is empty or too long.
    Jti,
    /// `ath` is not the hash of the access token sent with the proof.
    TokenHash,
    /// This process has seen the proof before.
    Replayed,
}

impl InvalidProof {
    /// The words for a problem detail.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Count => "exactly one DPoP proof is needed",
            Self::Malformed => "malformed",
            Self::Type => "typ is not dpop+jwt",
            Self::Algorithm => "its algorithm is not allowed",
            Self::Key => "its key is not a usable public key",
            Self::Signature => "its signature does not verify, or its claims are malformed",
            Self::Method => "it is for another method (htm)",
            Self::Url => "it is for another URL (htu)",
            Self::TooOld => "it is too old (iat)",
            Self::FromFuture => "it is from the future (iat)",
            Self::Jti => "its jti is missing or too long",
            Self::TokenHash => "it is for another token (ath)",
            Self::Replayed => "it was already used (jti)",
        }
    }
}

impl fmt::Display for InvalidProof {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Why the access token of a DPoP request, or a bound token where DPoP is on, was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InvalidDpopToken {
    /// The token does not verify, as a bearer would not. [`InvalidToken::BoundToken`] is a bound token sent as a
    /// bearer, or one with a binding this API cannot check.
    Token(InvalidToken),
    /// The token has no `cnf.jkt`: it is bound to no key.
    NotBound,
    /// The token's `cnf.jkt` is not the thumbprint of the proof's key.
    OtherKey,
}

impl InvalidDpopToken {
    /// The words for a problem detail.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Token(why) => why.as_str(),
            Self::NotBound => "it is not bound to a key (no cnf.jkt)",
            Self::OtherKey => "it is bound to another key than the proof's",
        }
    }
}

impl fmt::Display for InvalidDpopToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A request made with `Authorization: DPoP <token>`, as the router read it. It has no `Debug`, so that neither the
/// token nor a proof can be printed by accident.
#[derive(Clone, Copy)]
pub struct DpopRequest<'a> {
    /// The credential after the scheme; empty when there is none.
    pub token: &'a str,
    /// Every `DPoP` header of the request, in order; one that is not text is empty.
    pub proofs: &'a [&'a str],
    /// The request's method, as `htm` must name it.
    pub method: &'a str,
    /// The request's path as this API received it, without the query.
    pub path: &'a str,
}

/// Why a token was not turned into a [`Principal`]. **None of the variants holds the token**, nor a
/// claim of it: the message reaches logs and the body of a response.
#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    /// There is no token: no `Authorization` header, another scheme, or an empty token. The API
    /// answers `401`.
    #[error("no bearer token")]
    Missing,
    /// There is a token and it does not verify, for a reason from a closed set ([`InvalidToken`]): it can
    /// hold nothing of the token. The API answers `401`.
    #[error("the bearer token is not valid: {0}")]
    Invalid(InvalidToken),
    /// The token could not be checked because the keys of the issuer could not be fetched. It says
    /// nothing about the token. The API answers `503`, never `401`: a client that is told its good token is
    /// bad signs in again for nothing.
    ///
    /// The source is the failure to fetch the keys (a connect error, a status). **An implementation must not
    /// put the token, or a claim or a header of it, in it** (a fetch for `kid` X that fails must not say X):
    /// `Display` does not show it, but `Debug` and the chain of sources do, and the conformance suite
    /// reads all three.
    #[error("the issuer's keys are unavailable")]
    Unavailable(#[source] BoxError),
    /// A DPoP request whose proof is refused. The API answers `401`.
    #[error("the DPoP proof is not valid: {0}")]
    InvalidProof(InvalidProof),
    /// A token refused as a DPoP one (RFC 9449 §7.1): the token of a DPoP request, or a bound token sent as a
    /// bearer where DPoP is on. The API answers `401`.
    #[error("the access token is not valid: {0}")]
    InvalidDpopToken(InvalidDpopToken),
    /// There is no room to remember one more proof, so none is let in: a replay is never accepted for want of
    /// room. The API answers `503`.
    #[error("too many DPoP proofs are being tracked")]
    ReplayCacheFull,
}

impl Classify for AuthError {
    fn class(&self) -> ErrorClass {
        match self {
            Self::Missing
            | Self::Invalid(_)
            | Self::InvalidProof(_)
            | Self::InvalidDpopToken(_) => ErrorClass::Invalid,
            Self::Unavailable(_) | Self::ReplayCacheFull => ErrorClass::Transient,
        }
    }
}

/// Verifies a bearer token. OIDC ID or access tokens checked against the issuer's JWKS are the real
/// implementation (D6, `auth-oidc`); `MemoryAuthenticator` (feature `testkit`) is a table of tokens.
pub trait Authenticator: Send + Sync {
    /// The person `token` belongs to. `token` is the credential after the scheme (`Bearer `), or `None`
    /// when the request has none; the router reads the header, this reads the credential.
    ///
    /// # Errors
    ///
    /// [`AuthError::Missing`] for `None` and for an empty token, whatever the state of the keys (a
    /// request with no token needs none); [`AuthError::Invalid`] for a token that does not verify, with the
    /// reason that applies;
    /// [`AuthError::Unavailable`] when the keys cannot be fetched.
    fn authenticate(
        &self,
        token: Option<&str>,
    ) -> impl Future<Output = Result<Principal, AuthError>> + Send;

    /// Whether [`authenticate_dpop`](Self::authenticate_dpop) reads DPoP requests. `false` unless the
    /// implementation is configured for it: the router then does not read the `DPoP` scheme at all.
    fn accepts_dpop(&self) -> bool {
        false
    }

    /// The person of a DPoP request (RFC 9449 §7): the proof is checked, the token verified as a bearer's is, and
    /// the token must be bound to the proof's key. The default refuses, so an implementation accepts no proof it
    /// does not check.
    ///
    /// # Errors
    ///
    /// [`AuthError::InvalidProof`], [`AuthError::InvalidDpopToken`], [`AuthError::Unavailable`] or
    /// [`AuthError::ReplayCacheFull`]; [`AuthError::Missing`] by default.
    fn authenticate_dpop(
        &self,
        request: DpopRequest<'_>,
    ) -> impl Future<Output = Result<Principal, AuthError>> + Send {
        let _ = request;
        async { Err(AuthError::Missing) }
    }
}
