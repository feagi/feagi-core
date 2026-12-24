//! Which web pages may use the REST server. A browser lets a web page read a server's answers only
//! if the server sends cross-origin (CORS) headers, but it does not stop a page from sending a
//! request. So one setting does both jobs: pages it allows get the headers, and every other page is
//! refused with 403 before the request is routed or acted on.
//!
//! Requests without an `Origin` header (programs, not web pages) are served as they always were.
//! Works without `std` and without `alloc`

use picoserve::io::Read;
use picoserve::request::RequestParts;
use picoserve::response::{Body, Connection, HeadersIter, IntoResponse, Response, ResponseWriter, StatusCode};
use picoserve::routing::{Layer, Next};
use picoserve::ResponseSent;

//region Constants

/// Longest listed origin, in bytes
pub const MAX_WEB_PAGE_ORIGIN_LENGTH: usize = 128;

/// Most origins that can be listed
pub const MAX_WEB_PAGE_ORIGINS: usize = 8;

/// How long a browser may reuse the answer to a permission check, in seconds
const PREFLIGHT_MAX_AGE_SECONDS: u32 = 600;

/// Sent to a refused page. Names the setting so whoever runs the server knows what to change
const REFUSED_BODY: &str = "Refused: this web page is not allowed by the server's web page access setting.";

//endregion

//region Setting

/// Which web pages may use the REST server
// The list is stored inline, as there is no heap to box it on (embedded), so the variants differ in size
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Default)]
pub enum WebPageAccess {
    /// Only pages served from this computer (`localhost`, `*.localhost`, `127.0.0.0/8`, `[::1]`,
    /// on any scheme and port)
    #[default]
    ThisComputer,
    /// Pages from this computer, and the listed origins
    ThisComputerAnd(WebPageOrigins),
    /// Every web page. Meant for development only
    EveryPage,
}

/// A short list of web page origins, each `scheme://host` or `scheme://host:port`. Has no heap
/// allocation, so it works on embedded targets
#[derive(Debug, Clone)]
pub struct WebPageOrigins {
    origins: heapless::Vec<heapless::String<MAX_WEB_PAGE_ORIGIN_LENGTH>, MAX_WEB_PAGE_ORIGINS>,
}

impl WebPageOrigins {
    /// Checks and stores each origin. Fails on the first one that breaks a rule. `:443` after `https`
    /// and `:80` after `http` are dropped, as browsers leave a scheme's default port out
    pub fn try_from_origins<'a>(origins: impl IntoIterator<Item = &'a str>) -> Result<Self, WebPageOriginError> {
        let mut stored = heapless::Vec::new();
        for origin in origins {
            split_origin(origin)?;
            let origin = heapless::String::try_from(without_default_port(origin)).map_err(|_| WebPageOriginError::TooLong)?;
            stored.push(origin).map_err(|_| WebPageOriginError::TooMany)?;
        }
        Ok(Self { origins: stored })
    }

    /// Whether `origin` is listed, ignoring ASCII case
    fn contains(&self, origin: &str) -> bool {
        self.origins.iter().any(|listed| listed.eq_ignore_ascii_case(origin))
    }
}

/// Why an origin cannot be listed
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum WebPageOriginError {
    #[error("an origin must start with a scheme and `://`, such as `https://`")]
    MissingScheme,
    #[error("an origin must not contain spaces or control characters")]
    HasWhitespace,
    #[error("an origin must not contain a wildcard")]
    HasWildcard,
    #[error("an origin must not have a path, query, fragment or trailing slash")]
    HasPath,
    #[error("an origin must not have a user name")]
    HasUserInfo,
    #[error("an origin must have a host")]
    EmptyHost,
    #[error("an origin's host has characters a host cannot have")]
    InvalidHost,
    #[error("an origin's port must be a number from 0 to 65535")]
    InvalidPort,
    #[error("an origin is longer than {MAX_WEB_PAGE_ORIGIN_LENGTH} bytes")]
    TooLong,
    #[error("more than {MAX_WEB_PAGE_ORIGINS} origins")]
    TooMany,
}

//endregion

//region Decision

/// The `Origin` header of a request
#[derive(Debug, Clone, Copy)]
enum OriginHeader<'a> {
    /// Not sent
    Missing,
    Text(&'a str),
    /// Sent, but not text
    Unreadable,
}

/// What to do with a request
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AccessDecision {
    /// Not from a web page. Served as is
    NotFromWebPage,
    Allowed,
    Refused,
}

/// Decides from the policy and the request's `Origin` header. Parses the host, so a name that only
/// contains `localhost` or an address does not pass
fn decide(policy: &WebPageAccess, origin: OriginHeader<'_>) -> AccessDecision {
    let origin = match origin {
        OriginHeader::Missing => return AccessDecision::NotFromWebPage,
        OriginHeader::Unreadable if matches!(policy, WebPageAccess::EveryPage) => return AccessDecision::Allowed,
        OriginHeader::Unreadable => return AccessDecision::Refused,
        OriginHeader::Text(origin) => origin,
    };
    if matches!(policy, WebPageAccess::EveryPage) {
        return AccessDecision::Allowed;
    }
    let Ok(parts) = split_origin(origin) else {
        return AccessDecision::Refused;
    };
    let listed = match policy {
        WebPageAccess::ThisComputerAnd(origins) => origins.contains(origin),
        WebPageAccess::ThisComputer | WebPageAccess::EveryPage => false,
    };
    if is_loopback_host(parts.host) || listed {
        AccessDecision::Allowed
    } else {
        AccessDecision::Refused
    }
}

/// The pieces of an origin
struct OriginParts<'a> {
    host: &'a str,
}

/// Checks that `origin` is `scheme://host` or `scheme://host:port` and returns its host. A bracketed
/// IPv6 host keeps its brackets
fn split_origin(origin: &str) -> Result<OriginParts<'_>, WebPageOriginError> {
    if origin.len() > MAX_WEB_PAGE_ORIGIN_LENGTH {
        return Err(WebPageOriginError::TooLong);
    }
    if origin.chars().any(|character| character.is_whitespace() || character.is_control()) {
        return Err(WebPageOriginError::HasWhitespace);
    }
    if origin.contains('*') {
        return Err(WebPageOriginError::HasWildcard);
    }
    let (scheme, authority) = origin.split_once("://").ok_or(WebPageOriginError::MissingScheme)?;
    let mut scheme_characters = scheme.chars();
    let scheme_is_valid = scheme_characters.next().is_some_and(|first| first.is_ascii_alphabetic())
        && scheme_characters.all(|character| character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.'));
    if !scheme_is_valid {
        return Err(WebPageOriginError::MissingScheme);
    }
    if authority.contains(['/', '?', '#']) {
        return Err(WebPageOriginError::HasPath);
    }
    if authority.contains('@') {
        return Err(WebPageOriginError::HasUserInfo);
    }

    let (host, port) = if authority.starts_with('[') {
        let end = authority.find(']').ok_or(WebPageOriginError::InvalidHost)?;
        let (host, after) = authority.split_at(end + 1);
        let port = match after {
            "" => None,
            _ => Some(after.strip_prefix(':').ok_or(WebPageOriginError::InvalidHost)?),
        };
        if host.len() <= 2 || !host[1..end].chars().all(|character| character.is_ascii_hexdigit() || matches!(character, ':' | '.')) {
            return Err(WebPageOriginError::InvalidHost);
        }
        (host, port)
    } else {
        let (host, port) = match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        };
        if host.is_empty() {
            return Err(WebPageOriginError::EmptyHost);
        }
        if !host.chars().all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '.' | '_')) {
            return Err(WebPageOriginError::InvalidHost);
        }
        (host, port)
    };
    if let Some(port) = port {
        let digits_only = !port.is_empty() && port.len() <= 5 && port.bytes().all(|byte| byte.is_ascii_digit());
        if !digits_only || port.parse::<u16>().is_err() {
            return Err(WebPageOriginError::InvalidPort);
        }
    }
    Ok(OriginParts { host })
}

/// `origin` as a browser sends it, without the port when it is the default one of its scheme
fn without_default_port(origin: &str) -> &str {
    let default_port = match origin.split_once("://") {
        Some((scheme, _)) if scheme.eq_ignore_ascii_case("https") => ":443",
        Some((scheme, _)) if scheme.eq_ignore_ascii_case("http") => ":80",
        _ => return origin,
    };
    origin.strip_suffix(default_port).unwrap_or(origin)
}

/// Whether a host name is this computer: `localhost`, a name under `.localhost`, an IPv4 address in
/// `127.0.0.0/8`, or `[::1]`. Ignores ASCII case
fn is_loopback_host(host: &str) -> bool {
    const LOCALHOST: &str = "localhost";
    const LOCALHOST_SUFFIX: &str = ".localhost";
    if host.eq_ignore_ascii_case(LOCALHOST) || host == "[::1]" {
        return true;
    }
    // A name under .localhost needs a label before the suffix
    if host.len() > LOCALHOST_SUFFIX.len()
        && host.is_char_boundary(host.len() - LOCALHOST_SUFFIX.len())
        && host[host.len() - LOCALHOST_SUFFIX.len()..].eq_ignore_ascii_case(LOCALHOST_SUFFIX)
    {
        return true;
    }
    // Exactly four decimal numbers from 0 to 255, the first being 127
    let mut octets = host.split('.');
    let mut count = 0;
    let mut first = None;
    for octet in octets.by_ref() {
        let valid = !octet.is_empty() && octet.len() <= 3 && octet.bytes().all(|byte| byte.is_ascii_digit()) && octet.parse::<u8>().is_ok();
        if !valid {
            return false;
        }
        if count == 0 {
            first = octet.parse::<u8>().ok();
        }
        count += 1;
    }
    count == 4 && first == Some(127)
}

//endregion

//region Layer

/// A picoserve layer enforcing a [`WebPageAccess`] on every route below it
pub(super) struct WebPageAccessLayer {
    policy: WebPageAccess,
}

impl WebPageAccessLayer {
    pub(super) fn new(policy: WebPageAccess) -> Self {
        Self { policy }
    }
}

impl<State, PathParameters> Layer<State, PathParameters> for WebPageAccessLayer {
    type NextState = State;
    type NextPathParameters = PathParameters;

    async fn call_layer<'a, R: Read + 'a, NextLayer: Next<'a, R, State, PathParameters>, W: ResponseWriter<Error = R::Error>>(
        &self,
        next: NextLayer,
        state: &State,
        path_parameters: PathParameters,
        request_parts: RequestParts<'_>,
        response_writer: W,
    ) -> Result<ResponseSent, W::Error> {
        let origin = match request_parts.headers().get("Origin") {
            None => OriginHeader::Missing,
            Some(value) => match value.as_str() {
                Ok(text) => OriginHeader::Text(text),
                Err(_utf8_error) => OriginHeader::Unreadable,
            },
        };
        match decide(&self.policy, origin) {
            AccessDecision::NotFromWebPage => next.run(state, path_parameters, response_writer).await,
            AccessDecision::Refused => {
                let connection = next.into_connection().await?;
                (StatusCode::FORBIDDEN, REFUSED_BODY).write_to(connection, response_writer).await
            }
            AccessDecision::Allowed => {
                let every_page = matches!(self.policy, WebPageAccess::EveryPage);
                // Only text origins are echoed. An unreadable one is only allowed by `EveryPage`, which sends `*`
                let allow_origin = match origin {
                    OriginHeader::Text(text) if !every_page => text,
                    _ => "*",
                };
                let is_preflight = request_parts.method() == "OPTIONS" && request_parts.headers().get("Access-Control-Request-Method").is_some();
                if is_preflight {
                    let connection = next.into_connection().await?;
                    let headers = [
                        ("Access-Control-Allow-Origin", allow_origin),
                        ("Access-Control-Allow-Methods", "GET, POST, PUT, DELETE, PATCH"),
                        ("Access-Control-Allow-Headers", "*"),
                    ];
                    Response::empty(StatusCode::NO_CONTENT)
                        .with_headers(headers)
                        .with_header("Access-Control-Max-Age", PREFLIGHT_MAX_AGE_SECONDS)
                        .with_headers((!every_page).then_some(("Vary", "Origin")))
                        .write_to(connection, response_writer)
                        .await
                } else {
                    let writer = CrossOriginWriter { inner: response_writer, allow_origin, vary_origin: !every_page };
                    next.run(state, path_parameters, writer).await
                }
            }
        }
    }
}

/// Adds the headers an allowed page needs to any response, whatever its status
struct CrossOriginWriter<'o, W> {
    inner: W,
    allow_origin: &'o str,
    vary_origin: bool,
}

impl<W: ResponseWriter> ResponseWriter for CrossOriginWriter<'_, W> {
    type Error = W::Error;

    async fn write_response<R: Read<Error = Self::Error>, H: HeadersIter, B: Body>(
        self,
        connection: Connection<'_, R>,
        response: Response<H, B>,
    ) -> Result<ResponseSent, Self::Error> {
        let response = response
            .with_header("Access-Control-Allow-Origin", self.allow_origin)
            .with_headers(self.vary_origin.then_some(("Vary", "Origin")));
        self.inner.write_response(connection, response).await
    }
}

//endregion

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(origins: &[&str]) -> WebPageAccess {
        WebPageAccess::ThisComputerAnd(WebPageOrigins::try_from_origins(origins.iter().copied()).expect("origins are valid"))
    }

    fn allowed(policy: &WebPageAccess, origin: &str) -> bool {
        decide(policy, OriginHeader::Text(origin)) == AccessDecision::Allowed
    }

    #[test]
    fn no_origin_is_not_a_web_page_under_every_policy() {
        for policy in [WebPageAccess::ThisComputer, listed(&["https://a.example"]), WebPageAccess::EveryPage] {
            assert_eq!(decide(&policy, OriginHeader::Missing), AccessDecision::NotFromWebPage);
        }
    }

    #[test]
    fn every_page_allows_anything_even_unreadable() {
        let policy = WebPageAccess::EveryPage;
        assert!(allowed(&policy, "https://example.com"));
        assert!(allowed(&policy, "null"));
        assert_eq!(decide(&policy, OriginHeader::Unreadable), AccessDecision::Allowed);
    }

    #[test]
    fn this_computer_allows_loopback_hosts_on_any_scheme_and_port() {
        let policy = WebPageAccess::ThisComputer;
        for origin in [
            "http://localhost",
            "http://localhost:3000",
            "HTTPS://LocalHost:8443",
            "desktop-app://localhost",
            "http://desktop-app.localhost",
            "http://a.b.localhost:1",
            "http://127.0.0.1",
            "http://127.255.0.3:80",
            "http://[::1]",
            "http://[::1]:5173",
        ] {
            assert!(allowed(&policy, origin), "{origin} should be allowed");
        }
    }

    #[test]
    fn this_computer_refuses_everything_else() {
        let policy = WebPageAccess::ThisComputer;
        for origin in [
            "null",
            "",
            "https://example.com",
            "http://localhost.evil.com",
            "http://127.0.0.1.evil.com",
            "http://evil.com/localhost",
            "http://user@localhost",
            "http://localhost/",
            "http://.localhost",
            "http://128.0.0.1",
            "http://127.0.0",
            "http://127.0.0.1.5",
            "http://localhost:99999",
            "http://localhost:",
            "http://[::2]",
            "http://[::1",
            "localhost",
            "http://local host",
            "http://*.localhost",
            "http://evil.com#localhost",
        ] {
            assert!(!allowed(&policy, origin), "{origin:?} should be refused");
        }
        assert_eq!(decide(&policy, OriginHeader::Unreadable), AccessDecision::Refused);
    }

    #[test]
    fn listed_origin_needs_an_exact_match_ignoring_case() {
        let policy = listed(&["https://viewer.example", "https://other.example:8443"]);
        assert!(allowed(&policy, "https://viewer.example"));
        assert!(allowed(&policy, "HTTPS://Viewer.Example"));
        assert!(allowed(&policy, "https://other.example:8443"));
        assert!(allowed(&policy, "http://localhost"));
        assert!(!allowed(&policy, "https://viewer.example:8443"));
        assert!(!allowed(&policy, "http://viewer.example"));
        assert!(!allowed(&policy, "https://other.example"));
        assert!(!allowed(&policy, "https://viewer.example.evil.com"));
    }

    #[test]
    fn a_listed_default_port_matches_what_browsers_send() {
        let policy = listed(&["https://a.example:443", "http://b.example:80", "https://c.example:80"]);
        assert!(allowed(&policy, "https://a.example"));
        assert!(allowed(&policy, "http://b.example"));
        assert!(allowed(&policy, "https://c.example:80"));
        assert!(!allowed(&policy, "https://c.example"));
    }

    #[test]
    fn the_default_is_this_computer() {
        assert!(matches!(WebPageAccess::default(), WebPageAccess::ThisComputer));
    }

    #[test]
    fn constructor_accepts_valid_origins_and_the_empty_list() {
        assert!(WebPageOrigins::try_from_origins([]).is_ok());
        assert!(WebPageOrigins::try_from_origins(["https://a.example", "http://b.example:81", "x://[::1]:9"]).is_ok());
    }

    #[test]
    fn constructor_names_the_rule_that_failed() {
        let error = |origin: &'static str| WebPageOrigins::try_from_origins([origin]).unwrap_err();
        assert_eq!(error("a.example"), WebPageOriginError::MissingScheme);
        assert_eq!(error("://a.example"), WebPageOriginError::MissingScheme);
        assert_eq!(error("https://a.example/"), WebPageOriginError::HasPath);
        assert_eq!(error("https://a.example/x"), WebPageOriginError::HasPath);
        assert_eq!(error("https://a .example"), WebPageOriginError::HasWhitespace);
        assert_eq!(error("https://a.example "), WebPageOriginError::HasWhitespace);
        assert_eq!(error("https://*.example"), WebPageOriginError::HasWildcard);
        assert_eq!(error("*"), WebPageOriginError::HasWildcard);
        assert_eq!(error("https://me@a.example"), WebPageOriginError::HasUserInfo);
        assert_eq!(error("https://"), WebPageOriginError::EmptyHost);
        assert_eq!(error("https://:80"), WebPageOriginError::EmptyHost);
        assert_eq!(error("https://a.example:x"), WebPageOriginError::InvalidPort);
        assert_eq!(error("https://a.example:65536"), WebPageOriginError::InvalidPort);
        assert_eq!(error("https://a.example:"), WebPageOriginError::InvalidPort);
        assert_eq!(error("https://a$.example"), WebPageOriginError::InvalidHost);
    }

    #[test]
    fn constructor_rejects_too_long_and_too_many() {
        let long = alloc_free_long_origin();
        assert_eq!(WebPageOrigins::try_from_origins([long.as_str()]).unwrap_err(), WebPageOriginError::TooLong);
        let nine = ["https://a.example"; MAX_WEB_PAGE_ORIGINS + 1];
        assert_eq!(WebPageOrigins::try_from_origins(nine).unwrap_err(), WebPageOriginError::TooMany);
        let eight = ["https://a.example"; MAX_WEB_PAGE_ORIGINS];
        assert!(WebPageOrigins::try_from_origins(eight).is_ok());
    }

    /// `https://` plus a host that makes the whole origin one byte over the limit
    fn alloc_free_long_origin() -> heapless::String<{ MAX_WEB_PAGE_ORIGIN_LENGTH + 1 }> {
        let mut origin = heapless::String::new();
        origin.push_str("https://").unwrap();
        while origin.len() <= MAX_WEB_PAGE_ORIGIN_LENGTH {
            origin.push('a').unwrap();
        }
        origin
    }
}
