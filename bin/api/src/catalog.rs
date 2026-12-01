//! `GET` and `HEAD /.well-known/api-catalog`: the public catalogue of the APIs this server serves (AD-085, RFC 9727).
//!
//! The binary reads the `catalog` section of the configuration file (or derives one), turns it into a [`CatalogSpec`] and
//! builds a [`Catalog`]: the whole answer, written once at start. [`router`] is the route. It is **not** a route of
//! `aap_platform_api::ROUTES`: it needs no token, it is merged beside the API's router on the person's listener and
//! nowhere else, and it lists links and never data. [`Catalog::new`] refuses a link that names an operator path (`admin`,
//! `internal`, `metrics`, `debug`, `pprof`, `actuator`), carries credentials or a fragment, or an anchor with a query. A
//! refusal names the key and never the value.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, Method, Response, StatusCode, header};
use axum::routing::any;
use serde::Serialize;
use sha2::{Digest, Sha256};
use url::Url;

/// The path the catalogue is served on (RFC 9727, section 2).
pub const WELL_KNOWN_PATH: &str = "/.well-known/api-catalog";
/// The media type of the document (RFC 9727, section 4.2).
pub const MEDIA_TYPE: &str = "application/linkset+json";
/// The profile that marks a Linkset as an API catalogue (RFC 9727, section 4.2).
pub const PROFILE: &str = "https://www.rfc-editor.org/info/rfc9727";
/// How long a client may keep the answer when the file does not say: five minutes.
pub const DEFAULT_MAX_AGE_SECS: u64 = 300;
/// The longest `maxAgeSecs` a file may set: one day.
pub const MAX_AGE_LIMIT_SECS: u64 = 86_400;

/// Path segments a public catalogue never links to.
const INTERNAL_SEGMENTS: [&str; 6] = ["admin", "internal", "metrics", "debug", "pprof", "actuator"];

/// A rule of the `catalog` block that the file breaks: the key, and why. Never the value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogError {
    /// The key in the file, such as `catalog.apis[1].status[0].href`.
    pub key: String,
    /// What is wrong, in a fixed sentence.
    pub reason: String,
}

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.key, self.reason)
    }
}

impl std::error::Error for CatalogError {}

impl CatalogError {
    fn new(key: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            reason: reason.into(),
        }
    }
}

/// `catalog`: what the service publishes at `/.well-known/api-catalog`.
#[derive(Clone, Debug)]
pub struct CatalogSpec {
    /// The public origin: `https://host[:port]`, no path. It makes every `/path` in this block absolute.
    pub base_url: String,
    /// The APIs, one entry for each version of each. At least one.
    pub apis: Vec<ApiSpec>,
    /// Other catalogues this one points to (`api-catalog`, RFC 9727 section 4.3).
    pub catalogs: Vec<String>,
    /// Seconds a client may keep the answer (default 300, at most 86400).
    pub max_age_secs: Option<u64>,
}

/// One API: a context of the Linkset.
#[derive(Clone, Debug)]
pub struct ApiSpec {
    /// The API's root: an absolute URL or a `/path` on `baseUrl`. No query, no fragment.
    pub anchor: String,
    /// A name a person reads, 1 to 120 characters.
    pub title: String,
    /// `service-desc`: the machine-readable description (an OpenAPI document).
    pub service_desc: Vec<LinkSpec>,
    /// `service-doc`: the documentation a person reads.
    pub service_doc: Vec<LinkSpec>,
    /// `status`: the health endpoint. Required.
    pub status: Vec<LinkSpec>,
    /// `service-meta`: other machine-readable metadata.
    pub service_meta: Vec<LinkSpec>,
}

/// One link target.
#[derive(Clone, Debug)]
pub struct LinkSpec {
    /// An absolute URL or a `/path` on `baseUrl`.
    pub href: String,
    /// The media type of the target, if known.
    pub media_type: Option<String>,
    /// A short label.
    pub title: Option<String>,
}

#[derive(Serialize)]
struct Linkset {
    linkset: Vec<Context>,
}

/// A link context object. An empty relation is left out (RFC 9264 allows no empty array).
#[derive(Serialize, Default)]
struct Context {
    anchor: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    item: Vec<Target>,
    #[serde(rename = "api-catalog", skip_serializing_if = "Vec::is_empty")]
    api_catalog: Vec<Target>,
    #[serde(rename = "service-desc", skip_serializing_if = "Vec::is_empty")]
    service_desc: Vec<Target>,
    #[serde(rename = "service-doc", skip_serializing_if = "Vec::is_empty")]
    service_doc: Vec<Target>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    status: Vec<Target>,
    #[serde(rename = "service-meta", skip_serializing_if = "Vec::is_empty")]
    service_meta: Vec<Target>,
}

#[derive(Serialize)]
struct Target {
    href: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    media_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
}

struct Resolver<'a> {
    origin: &'a Url,
    errors: &'a mut Vec<CatalogError>,
}

impl Resolver<'_> {
    fn refuse(&mut self, key: &str, reason: &str) -> Option<String> {
        self.errors.push(CatalogError::new(key, reason));
        None
    }

    /// Resolve `raw` against the origin; `query` says whether a query string is allowed (a link may, an anchor may not).
    fn resolve(&mut self, key: &str, raw: &str, query: bool) -> Option<String> {
        let raw = raw.trim();
        if raw.is_empty() {
            return self.refuse(key, "must not be empty");
        }
        let text = if raw.starts_with('/') && !raw.starts_with("//") {
            format!("{}{raw}", self.origin.as_str().trim_end_matches('/'))
        } else {
            raw.to_owned()
        };
        let Ok(url) = Url::parse(&text) else {
            return self.refuse(key, "expected an absolute http(s) URL or a /path");
        };
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            return self.refuse(key, "expected an absolute http(s) URL or a /path");
        }
        if !url.username().is_empty() || url.password().is_some() {
            return self.refuse(key, "must not carry credentials");
        }
        if url.fragment().is_some() {
            return self.refuse(key, "must not carry a fragment");
        }
        if !query && url.query().is_some() {
            return self.refuse(key, "must not carry a query");
        }
        let internal = url
            .path_segments()
            .is_some_and(|mut segments| segments.any(internal_segment));
        if internal {
            return self.refuse(
                key,
                "names an internal path, which a public catalogue never lists",
            );
        }
        Some(url.to_string())
    }
}

/// Whether one raw path segment names an internal path once its percent-escapes are decoded. A segment that decodes to
/// one holding a `/` is refused too: `%2F` could hide an internal segment from the check.
fn internal_segment(raw: &str) -> bool {
    let decoded = percent_decode(raw);
    decoded.contains('/')
        || INTERNAL_SEGMENTS
            .iter()
            .any(|name| decoded.eq_ignore_ascii_case(name))
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| char::from(b).to_digit(16);
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(u8::try_from(h * 16 + l).unwrap_or(b'?'));
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn media_type_ok(media_type: &str) -> bool {
    media_type.contains('/')
        && media_type.len() <= 120
        && media_type.chars().all(|c| c.is_ascii_graphic() || c == ' ')
}

struct Document {
    own: String,
    linkset: Linkset,
    max_age: u64,
}

impl CatalogSpec {
    fn build(&self, prefix: &str) -> Result<Document, Vec<CatalogError>> {
        let mut errors = Vec::new();
        let Some(origin) = self.origin(prefix, &mut errors) else {
            return Err(errors);
        };
        if self.apis.is_empty() {
            errors.push(CatalogError::new(
                format!("{prefix}.apis"),
                "name at least one API",
            ));
        }
        if let Some(age) = self.max_age_secs
            && !(1..=MAX_AGE_LIMIT_SECS).contains(&age)
        {
            errors.push(CatalogError::new(
                format!("{prefix}.maxAgeSecs"),
                "expected a whole number of seconds between 1 and 86400",
            ));
        }
        let own = format!("{}{WELL_KNOWN_PATH}", origin.as_str().trim_end_matches('/'));
        let mut resolver = Resolver {
            origin: &origin,
            errors: &mut errors,
        };
        let mut catalogs = Vec::new();
        for (index, catalog) in self.catalogs.iter().enumerate() {
            let key = format!("{prefix}.catalogs[{index}]");
            if let Some(href) = resolver.resolve(&key, catalog, false) {
                catalogs.push(Target {
                    href,
                    media_type: None,
                    title: None,
                });
            }
        }
        let mut items = Vec::new();
        let mut contexts = Vec::new();
        let mut seen = BTreeSet::new();
        for (index, api) in self.apis.iter().enumerate() {
            let key = format!("{prefix}.apis[{index}]");
            if let Some((item, context)) = api.build(&key, &mut resolver) {
                if !seen.insert(item.href.clone()) {
                    resolver.errors.push(CatalogError::new(
                        format!("{key}.anchor"),
                        "is listed twice",
                    ));
                }
                items.push(item);
                contexts.push(context);
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        let mut linkset = vec![Context {
            anchor: own.clone(),
            item: items,
            api_catalog: catalogs,
            ..Context::default()
        }];
        linkset.extend(contexts);
        Ok(Document {
            own,
            linkset: Linkset { linkset },
            max_age: self.max_age_secs.unwrap_or(DEFAULT_MAX_AGE_SECS),
        })
    }

    fn origin(&self, prefix: &str, errors: &mut Vec<CatalogError>) -> Option<Url> {
        let key = format!("{prefix}.baseUrl");
        let Ok(url) = Url::parse(self.base_url.trim()) else {
            errors.push(CatalogError::new(
                key,
                "expected an origin such as https://host",
            ));
            return None;
        };
        let origin_only = matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && matches!(url.path(), "" | "/");
        if !origin_only {
            errors.push(CatalogError::new(
                key,
                "expected an http(s) origin with no path, query, fragment or credentials: the well-known path is at the root",
            ));
            return None;
        }
        Some(url)
    }
}

impl ApiSpec {
    fn build(&self, key: &str, resolver: &mut Resolver<'_>) -> Option<(Target, Context)> {
        let title = self.title.trim();
        if title.is_empty() || title.chars().count() > 120 {
            resolver.errors.push(CatalogError::new(
                format!("{key}.title"),
                "expected 1 to 120 characters",
            ));
        }
        if self.service_desc.is_empty() && self.service_doc.is_empty() {
            resolver.errors.push(CatalogError::new(
                key,
                "needs a serviceDesc or a serviceDoc link",
            ));
        }
        if self.status.is_empty() {
            resolver.errors.push(CatalogError::new(
                format!("{key}.status"),
                "needs a status link",
            ));
        }
        let anchor = resolver.resolve(&format!("{key}.anchor"), &self.anchor, false);
        let service_desc = links(resolver, key, "serviceDesc", &self.service_desc);
        let service_doc = links(resolver, key, "serviceDoc", &self.service_doc);
        let status = links(resolver, key, "status", &self.status);
        let service_meta = links(resolver, key, "serviceMeta", &self.service_meta);
        let anchor = anchor?;
        Some((
            Target {
                href: anchor.clone(),
                media_type: None,
                title: Some(title.to_owned()),
            },
            Context {
                anchor,
                service_desc,
                service_doc,
                status,
                service_meta,
                ..Context::default()
            },
        ))
    }
}

fn links(
    resolver: &mut Resolver<'_>,
    key: &str,
    relation: &str,
    section: &[LinkSpec],
) -> Vec<Target> {
    let mut targets = Vec::new();
    for (index, link) in section.iter().enumerate() {
        let key = format!("{key}.{relation}[{index}]");
        if let Some(media_type) = &link.media_type
            && !media_type_ok(media_type)
        {
            resolver.errors.push(CatalogError::new(
                format!("{key}.type"),
                "expected a media type such as application/json",
            ));
        }
        if let Some(title) = &link.title
            && (title.trim().is_empty() || title.chars().count() > 120)
        {
            resolver.errors.push(CatalogError::new(
                format!("{key}.title"),
                "expected 1 to 120 characters",
            ));
        }
        if let Some(href) = resolver.resolve(&format!("{key}.href"), &link.href, true) {
            targets.push(Target {
                href,
                media_type: link.media_type.clone(),
                title: link.title.clone(),
            });
        }
    }
    targets
}

/// The answer of `/.well-known/api-catalog`, built once. Cloning shares it.
#[derive(Clone)]
pub struct Catalog {
    inner: Arc<Inner>,
}

struct Inner {
    body: Bytes,
    content_type: HeaderValue,
    link: HeaderValue,
    cache_control: HeaderValue,
    etag: HeaderValue,
    url: String,
}

impl fmt::Debug for Catalog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Catalog")
            .field("url", &self.inner.url)
            .finish_non_exhaustive()
    }
}

impl Catalog {
    /// Check `section` and build the answer. The keys of the refusals are the configuration file's, under `catalog`.
    ///
    /// # Errors
    /// Every rule the section breaks, each naming its key under `catalog`. The class of each is `invalid`.
    pub fn new(section: &CatalogSpec) -> Result<Self, Vec<CatalogError>> {
        let document = section.build("catalog")?;
        let fail = |reason: &str| vec![CatalogError::new("catalog", reason)];
        let body = serde_json::to_vec(&document.linkset)
            .map_err(|_| fail("the document could not be written"))?;
        let digest = Sha256::digest(&body);
        let hex: String = digest
            .iter()
            .take(16)
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let etag = format!("\"{hex}\"");
        let header = |value: String| {
            HeaderValue::from_str(&value).map_err(|_| fail("a header could not be written"))
        };
        Ok(Self {
            inner: Arc::new(Inner {
                content_type: header(format!("{MEDIA_TYPE}; profile=\"{PROFILE}\""))?,
                link: header(format!("<{}>; rel=\"api-catalog\"", document.own))?,
                cache_control: header(format!("public, max-age={}", document.max_age))?,
                etag: header(etag)?,
                url: document.own,
                body: Bytes::from(body),
            }),
        })
    }

    /// The catalogue's own URL, `{origin}/.well-known/api-catalog`.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.inner.url
    }

    /// The document, as served.
    #[cfg(test)]
    #[must_use]
    pub fn body(&self) -> &Bytes {
        &self.inner.body
    }

    /// The answer to a request for the well-known path: `200` with the document, `304` when `If-None-Match` names the
    /// current `ETag`, `405` with `Allow: GET, HEAD` for any other method. `HEAD` has the headers of `GET` and no body.
    #[must_use]
    pub fn response(&self, method: &Method, request_headers: &HeaderMap) -> Response<Bytes> {
        let inner = &*self.inner;
        let mut response = Response::new(Bytes::new());
        if method != Method::GET && method != Method::HEAD {
            *response.status_mut() = StatusCode::METHOD_NOT_ALLOWED;
            response
                .headers_mut()
                .insert(header::ALLOW, HeaderValue::from_static("GET, HEAD"));
            return response;
        }
        let headers = response.headers_mut();
        headers.insert(header::LINK, inner.link.clone());
        headers.insert(header::CACHE_CONTROL, inner.cache_control.clone());
        headers.insert(header::ETAG, inner.etag.clone());
        headers.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
        if etag_matches(request_headers, &inner.etag) {
            *response.status_mut() = StatusCode::NOT_MODIFIED;
            return response;
        }
        let headers = response.headers_mut();
        headers.insert(header::CONTENT_TYPE, inner.content_type.clone());
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from(inner.body.len()));
        if method == Method::GET {
            *response.body_mut() = inner.body.clone();
        }
        response
    }
}

/// The route of the catalogue: any method, answered by [`Catalog::response`]. Merge it beside `aap_platform_api::router` on the
/// person's listener, never on the workload listener: it asks for no credential, and it is not a route of the table.
pub fn router(catalog: Catalog) -> Router {
    Router::new()
        .route(WELL_KNOWN_PATH, any(serve))
        .with_state(catalog)
}

async fn serve(
    State(catalog): State<Catalog>,
    method: Method,
    headers: HeaderMap,
) -> Response<Body> {
    catalog.response(&method, &headers).map(Body::from)
}

/// Whether `If-None-Match` names `etag` (weak comparison, RFC 9110 section 13.1.2), or `*`.
fn etag_matches(headers: &HeaderMap, etag: &HeaderValue) -> bool {
    let Ok(current) = etag.to_str() else {
        return false;
    };
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .any(|candidate| candidate == "*" || candidate.trim_start_matches("W/") == current)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use axum::Router;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::routing::get;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    fn link(href: &str, media_type: Option<&str>, title: Option<&str>) -> LinkSpec {
        LinkSpec {
            href: href.to_owned(),
            media_type: media_type.map(str::to_owned),
            title: title.map(str::to_owned),
        }
    }

    /// The example of `docs/reference/api-catalog.md`.
    fn example() -> CatalogSpec {
        CatalogSpec {
            base_url: "https://platform.example.test".to_owned(),
            apis: vec![ApiSpec {
                anchor: "/v1".to_owned(),
                title: "Platform API v1".to_owned(),
                service_desc: vec![link("/v1/openapi.json", Some("application/json"), None)],
                service_doc: vec![link(
                    "https://docs.example.test/platform",
                    Some("text/html"),
                    None,
                )],
                status: vec![link("https://health.example.test/readyz", None, None)],
                service_meta: Vec::new(),
            }],
            catalogs: Vec::new(),
            max_age_secs: None,
        }
    }

    fn refusals(spec: &CatalogSpec) -> Vec<String> {
        Catalog::new(spec)
            .expect_err("a rule is broken")
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    /// The catalogue beside a stand-in for the guarded API, which answers 401 to everything.
    fn app() -> Router {
        Router::new()
            .route("/v1/me", get(|| async { StatusCode::UNAUTHORIZED }))
            .merge(router(Catalog::new(&example()).unwrap()))
    }

    async fn send(
        app: &Router,
        method: &str,
        headers: &[(&str, &str)],
    ) -> axum::http::Response<Body> {
        let mut r = Request::builder().method(method).uri(WELL_KNOWN_PATH);
        for (k, v) in headers {
            r = r.header(*k, *v);
        }
        app.clone()
            .oneshot(r.body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    async fn text(response: axum::http::Response<Body>) -> String {
        String::from_utf8(
            axum::body::to_bytes(response.into_body(), 1 << 16)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn the_catalogue_is_a_linkset_with_the_profile_and_the_headers_of_the_reference() {
        let response = send(&app(), "GET", &[]).await;
        assert_eq!(response.status(), StatusCode::OK);
        let h = response.headers().clone();
        assert_eq!(
            h["content-type"],
            "application/linkset+json; profile=\"https://www.rfc-editor.org/info/rfc9727\""
        );
        assert_eq!(
            h["link"],
            "<https://platform.example.test/.well-known/api-catalog>; rel=\"api-catalog\""
        );
        assert_eq!(h["cache-control"], "public, max-age=300");
        assert_eq!(h["x-content-type-options"], "nosniff");
        let body = text(response).await;
        assert_eq!(
            h["content-length"].to_str().unwrap(),
            body.len().to_string()
        );
        let document: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            document,
            json!({"linkset": [
                {"anchor": "https://platform.example.test/.well-known/api-catalog",
                 "item": [{"href": "https://platform.example.test/v1", "title": "Platform API v1"}]},
                {"anchor": "https://platform.example.test/v1",
                 "service-desc": [{"href": "https://platform.example.test/v1/openapi.json", "type": "application/json"}],
                 "service-doc": [{"href": "https://docs.example.test/platform", "type": "text/html"}],
                 "status": [{"href": "https://health.example.test/readyz"}]},
            ]})
        );
    }

    #[tokio::test]
    async fn head_has_the_headers_of_get_and_no_body() {
        let app = app();
        let get = send(&app, "GET", &[]).await;
        let head = send(&app, "HEAD", &[]).await;
        assert_eq!(head.status(), StatusCode::OK);
        for name in [
            "content-type",
            "link",
            "cache-control",
            "etag",
            "content-length",
        ] {
            assert_eq!(head.headers()[name], get.headers()[name], "{name}");
        }
        assert!(text(head).await.is_empty());
    }

    #[tokio::test]
    async fn a_matching_etag_is_a_304_with_no_body_and_a_stale_one_is_a_200() {
        let app = app();
        let etag = send(&app, "GET", &[]).await.headers()["etag"]
            .to_str()
            .unwrap()
            .to_owned();
        for value in [
            etag.clone(),
            format!("W/{etag}"),
            format!("\"other\", {etag}"),
            "*".to_owned(),
        ] {
            let answer = send(&app, "GET", &[("if-none-match", &value)]).await;
            assert_eq!(answer.status(), StatusCode::NOT_MODIFIED, "{value}");
            assert_eq!(answer.headers()["etag"], etag.as_str());
            assert!(
                answer.headers().contains_key("link")
                    && answer.headers().contains_key("cache-control")
            );
            assert!(text(answer).await.is_empty());
        }
        assert_eq!(
            send(&app, "GET", &[("if-none-match", "\"stale\"")])
                .await
                .status(),
            200
        );
    }

    #[tokio::test]
    async fn any_other_method_is_a_405_that_names_get_and_head() {
        let app = app();
        for method in ["POST", "PUT", "PATCH", "DELETE", "OPTIONS"] {
            let answer = send(&app, method, &[]).await;
            assert_eq!(answer.status(), StatusCode::METHOD_NOT_ALLOWED, "{method}");
            assert_eq!(answer.headers()["allow"], "GET, HEAD", "{method}");
        }
    }

    #[tokio::test]
    async fn the_catalogue_needs_no_credential_while_the_api_beside_it_stays_closed() {
        let app = app();
        assert_eq!(send(&app, "GET", &[]).await.status(), 200);
        assert_eq!(
            send(&app, "GET", &[("authorization", "Bearer nope")])
                .await
                .status(),
            200
        );
        let api = app
            .clone()
            .oneshot(Request::get("/v1/me").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(api.status(), StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn an_operator_path_credentials_or_a_fragment_are_refused_naming_the_key_and_never_the_value() {
        for (href, reason) in [
            ("/admin/zzz", "names an internal path"),
            ("/v1/Internal/zzz", "names an internal path"),
            ("/metrics", "names an internal path"),
            ("/debug/zzz", "names an internal path"),
            ("/pprof/zzz", "names an internal path"),
            ("/actuator/zzz", "names an internal path"),
            ("/adm%69n/x", "names an internal path"),
            ("/%61dmin", "names an internal path"),
            ("/v1/%4DETRICS", "names an internal path"),
            ("/v1%2Fadmin/x", "names an internal path"),
            (
                "https://user:zzz@host.example.test/readyz",
                "must not carry credentials",
            ),
            ("/readyz#zzz", "must not carry a fragment"),
            (
                "ftp://host.example.test/zzz",
                "expected an absolute http(s) URL or a /path",
            ),
            ("", "must not be empty"),
        ] {
            let mut spec = example();
            spec.apis[0].status = vec![link(href, None, None)];
            let messages = refusals(&spec);
            assert_eq!(messages.len(), 1, "{href}: {messages:?}");
            assert!(
                messages[0].starts_with("catalog.apis[0].status[0].href: "),
                "{messages:?}"
            );
            assert!(messages[0].contains(reason), "{href}: {messages:?}");
            assert!(!messages[0].contains("zzz"), "{messages:?}");
        }
    }

    #[test]
    fn the_origin_the_anchor_and_the_required_relations_are_checked() {
        for base in [
            "https://host.example.test/path",
            "https://u:zzz@host.example.test",
            "nonsense",
        ] {
            let mut spec = example();
            spec.base_url = base.to_owned();
            let messages = refusals(&spec);
            assert!(messages[0].starts_with("catalog.baseUrl: "), "{messages:?}");
            assert!(!messages[0].contains("zzz") && !messages[0].contains("nonsense"));
        }
        let mut spec = example();
        spec.apis[0].anchor = "/v1?x=1".to_owned();
        assert_eq!(
            refusals(&spec),
            ["catalog.apis[0].anchor: must not carry a query"]
        );
        let mut spec = example();
        spec.apis[0].service_desc.clear();
        spec.apis[0].service_doc.clear();
        assert_eq!(
            refusals(&spec),
            ["catalog.apis[0]: needs a serviceDesc or a serviceDoc link"]
        );
        let mut spec = example();
        spec.apis[0].status.clear();
        assert_eq!(
            refusals(&spec),
            ["catalog.apis[0].status: needs a status link"]
        );
        let mut spec = example();
        spec.apis.clear();
        assert_eq!(refusals(&spec), ["catalog.apis: name at least one API"]);
        let mut spec = example();
        let twin = spec.apis[0].clone();
        spec.apis.push(twin);
        assert_eq!(refusals(&spec), ["catalog.apis[1].anchor: is listed twice"]);
        let mut spec = example();
        spec.max_age_secs = Some(0);
        assert!(refusals(&spec)[0].starts_with("catalog.maxAgeSecs: "));
    }
}
