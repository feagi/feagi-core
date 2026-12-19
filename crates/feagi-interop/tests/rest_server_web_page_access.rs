//! Runs the std REST server with each web page access setting and makes HTTP requests with and
//! without an `Origin` header to it.
//!
//! Run with:
//! `cargo test -p feagi-interop --features std,transport_rest --test rest_server_web_page_access`

#![cfg(all(feature = "std", feature = "transport_rest"))]

mod common;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};

use common::{start_counting_coffee_shop, ShopGroup};
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_interop::transport::rest::server::server_basis::RestServerWorkerBuilder;
use feagi_interop::transport::rest::server::server_std::StdRestServerBuilder;
use feagi_interop::transport::rest::server::web_page_access::{WebPageAccess, WebPageOrigins};

/// A route added by the server itself, outside the message categories
const STARTUP_ROUTE: &str = "/v1/agent/capabilities/all";

/// What the server answered
struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Answer {
    /// The value of a header, ignoring the case of its name
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(header, _)| header.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }

    /// Whether any header is a cross-origin one
    fn has_cross_origin_headers(&self) -> bool {
        self.headers.iter().any(|(name, _)| name.to_ascii_lowercase().starts_with("access-control-"))
    }
}

/// Sends one HTTP request and returns the answer. `extra_headers` are added to the request as given
fn request(port: u16, method: &str, path: &str, extra_headers: &[(&str, &str)], content_type: &str, body: &str) -> Answer {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("server accepts connections");
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n", body.len());
    for (name, value) in extra_headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    write!(stream, "{head}\r\n{body}").unwrap();

    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap_or((response.as_str(), ""));
    let mut lines = head.split("\r\n");
    let status = lines.next().and_then(|line| line.split(' ').nth(1)).and_then(|code| code.parse().ok()).expect("response has a status line");
    let headers = lines.filter_map(|line| line.split_once(':')).map(|(name, value)| (name.trim().to_string(), value.trim().to_string())).collect();
    Answer { status, headers, body: body.trim().to_string() }
}

fn get(port: u16, path: &str, origin: Option<&str>) -> Answer {
    let headers: Vec<(&str, &str)> = origin.map(|origin| ("Origin", origin)).into_iter().collect();
    request(port, "GET", path, &headers, "application/json", "")
}

/// Runs `check` against a server using `access`, and stops it. `check` gets how many requests the
/// responder has answered
fn with_server(port: u16, access: WebPageAccess, check: impl FnOnce(&AtomicUsize)) {
    let (group, configurables, responder_thread, answered) = start_counting_coffee_shop("downtown");
    let address: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let mut builder = StdRestServerBuilder::<ShopGroup>::new(address);
    builder.web_page_access = access;
    let (mut server, ()) = builder.build_worker(&FeagiStdThreadSpawner, (group, configurables)).expect("REST server starts");

    check(answered);

    block_on_thread(server.stop()).expect("REST server acknowledges stopping");
    server.join().expect("REST server worker did not panic");
    responder_thread.join().unwrap();
}

#[test]
fn request_without_origin_is_served_as_before() {
    with_server(18740, WebPageAccess::default(), |_answered| {
        let answer = get(18740, "/shops/downtown/status", None);
        assert_eq!((answer.status, answer.body.as_str()), (200, r#"{"open":true}"#));
        assert!(!answer.has_cross_origin_headers(), "{:?}", answer.headers);
        assert_eq!(get(18740, "/shops/downtown/orders/7", None).status, 200);
        assert_eq!(request(18740, "OPTIONS", "/shops/downtown/orders/7", &[], "application/json", "").status, 405);
        assert_eq!(request(18740, "POST", "/shops/downtown/orders", &[], "text/plain", r#"{"drink":1,"size":3}"#).status, 200);
    });
}

#[test]
fn page_on_this_computer_reads_with_cross_origin_headers() {
    with_server(18741, WebPageAccess::default(), |_answered| {
        for origin in ["desktop-app://localhost", "http://desktop-app.localhost", "http://127.0.0.1:3000"] {
            let answer = get(18741, "/shops/downtown/status", Some(origin));
            assert_eq!((answer.status, answer.body.as_str()), (200, r#"{"open":true}"#), "{origin}");
            assert_eq!(answer.header("Access-Control-Allow-Origin"), Some(origin));
            assert_eq!(answer.header("Vary"), Some("Origin"));
            assert_eq!(answer.header("Access-Control-Allow-Credentials"), None);
        }
    });
}

#[test]
fn preflight_from_an_allowed_page_is_answered_with_204() {
    with_server(18742, WebPageAccess::default(), |answered| {
        let headers = [("Origin", "desktop-app://localhost"), ("Access-Control-Request-Method", "PUT"), ("Access-Control-Request-Headers", "content-type")];
        // Both paths answered OPTIONS with 405 before
        for path in ["/shops/downtown/stock", "/shops/downtown/orders/7", STARTUP_ROUTE, "/not/a/route"] {
            let answer = request(18742, "OPTIONS", path, &headers, "application/json", "");
            assert_eq!(answer.status, 204, "{path}");
            assert_eq!(answer.header("Access-Control-Allow-Origin"), Some("desktop-app://localhost"));
            assert_eq!(answer.header("Access-Control-Allow-Methods"), Some("GET, POST, PUT, DELETE, PATCH"));
            assert_eq!(answer.header("Access-Control-Allow-Headers"), Some("*"));
            assert_eq!(answer.header("Access-Control-Max-Age"), Some("600"));
            assert_eq!(answer.header("Vary"), Some("Origin"));
            assert_eq!(answer.header("Access-Control-Allow-Credentials"), None);
        }
        assert_eq!(answered.load(Ordering::SeqCst), 0, "a preflight reaches no responder");

        // A preflight from a page that is not allowed is refused
        let answer = request(18742, "OPTIONS", "/shops/downtown/stock", &[("Origin", "https://example.com"), ("Access-Control-Request-Method", "PUT")], "application/json", "");
        assert_eq!(answer.status, 403);
        assert!(!answer.has_cross_origin_headers());
    });
}

#[test]
fn page_that_is_not_allowed_is_refused_before_the_request_is_acted_on() {
    with_server(18743, WebPageAccess::default(), |answered| {
        let answer = request(18743, "POST", "/shops/downtown/orders", &[("Origin", "https://example.com")], "text/plain", r#"{"drink":1,"size":3}"#);
        assert_eq!(answer.status, 403);
        assert!(answer.body.contains("web page access"), "{}", answer.body);
        assert!(!answer.has_cross_origin_headers());
        assert_eq!(answered.load(Ordering::SeqCst), 0, "the responder never got the request");

        for origin in ["null", "http://localhost.evil.com", "http://127.0.0.1.evil.com", "http://evil.com/localhost", "http://user@localhost"] {
            let answer = get(18743, "/shops/downtown/status", Some(origin));
            assert_eq!(answer.status, 403, "{origin}");
            assert!(!answer.has_cross_origin_headers());
        }
        assert_eq!(answered.load(Ordering::SeqCst), 0);

        // Programs are still served, and then the responder is reached
        assert_eq!(get(18743, "/shops/downtown/status", None).status, 200);
        assert_eq!(answered.load(Ordering::SeqCst), 1);
    });
}

#[test]
fn every_page_is_allowed_with_a_wildcard() {
    with_server(18744, WebPageAccess::EveryPage, |answered| {
        let answer = request(18744, "POST", "/shops/downtown/orders", &[("Origin", "https://example.com")], "text/plain", r#"{"drink":1,"size":3}"#);
        assert_eq!((answer.status, answer.body.as_str()), (200, r#"{"order_id":44}"#));
        assert_eq!(answer.header("Access-Control-Allow-Origin"), Some("*"));
        assert_eq!(answer.header("Vary"), None);
        assert_eq!(answer.header("Access-Control-Allow-Credentials"), None);
        assert_eq!(answered.load(Ordering::SeqCst), 1);

        let preflight = request(18744, "OPTIONS", "/shops/downtown/stock", &[("Origin", "https://example.com"), ("Access-Control-Request-Method", "PUT")], "application/json", "");
        assert_eq!(preflight.status, 204);
        assert_eq!(preflight.header("Access-Control-Allow-Origin"), Some("*"));
    });
}

#[test]
fn listed_origin_is_allowed_and_a_near_miss_is_refused() {
    let origins = WebPageOrigins::try_from_origins(["https://viewer.example:8443"]).unwrap();
    with_server(18745, WebPageAccess::ThisComputerAnd(origins), |_answered| {
        let answer = get(18745, "/shops/downtown/status", Some("https://viewer.example:8443"));
        assert_eq!(answer.status, 200);
        assert_eq!(answer.header("Access-Control-Allow-Origin"), Some("https://viewer.example:8443"));
        assert_eq!(answer.header("Vary"), Some("Origin"));

        assert_eq!(get(18745, "/shops/downtown/status", Some("https://viewer.example:8444")).status, 403);
        assert_eq!(get(18745, "/shops/downtown/status", Some("https://viewer.example")).status, 403);
        // This computer stays allowed
        assert_eq!(get(18745, "/shops/downtown/status", Some("http://localhost:5173")).status, 200);
    });
}

#[test]
fn routes_added_at_startup_are_guarded_too() {
    with_server(18746, WebPageAccess::default(), |_answered| {
        let refused = get(18746, STARTUP_ROUTE, Some("https://example.com"));
        assert_eq!(refused.status, 403);
        assert!(!refused.has_cross_origin_headers());

        let allowed = get(18746, STARTUP_ROUTE, Some("desktop-app://localhost"));
        assert_eq!((allowed.status, allowed.body.as_str()), (200, "{}"));
        assert_eq!(allowed.header("Access-Control-Allow-Origin"), Some("desktop-app://localhost"));

        let no_origin = get(18746, STARTUP_ROUTE, None);
        assert_eq!(no_origin.status, 200);
        assert!(!no_origin.has_cross_origin_headers());
    });
}

#[test]
fn error_answers_to_an_allowed_page_carry_the_header() {
    with_server(18747, WebPageAccess::default(), |_answered| {
        let origin = "desktop-app://localhost";
        for (method, path, status) in [("GET", "/not/a/route", 404), ("GET", "/shops/downtown/orders/8", 400), ("PUT", "/shops/downtown/orders/7", 405)] {
            let answer = request(18747, method, path, &[("Origin", origin)], "application/json", "");
            assert_eq!(answer.status, status, "{method} {path}");
            assert_eq!(answer.header("Access-Control-Allow-Origin"), Some(origin), "{method} {path}");
        }
    });
}
