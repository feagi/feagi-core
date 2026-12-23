//! File routes, long bodies and several connections of the REST server.
//! Run with `--features std,transport_rest`, and `-- --ignored` for the two slow checks

#![cfg(all(feature = "std", feature = "transport_rest"))]

#[path = "common/mod.rs"]
mod common;

use common::*;
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_interop::transport::rest::server::file_routes::{FileBody, FileRefusal, FileResponse, FileRoute, RestFiles};
use feagi_interop::transport::rest::server::server_basis::RestServerWorkerBuilder;
use feagi_interop::transport::rest::server::server_std::StdRestServerBuilder;
use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

//region Memory of the process

struct Counting;
static HELD: AtomicUsize = AtomicUsize::new(0);
static MOST_HELD: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let held = HELD.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        MOST_HELD.fetch_max(held, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        HELD.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

//endregion

const MB: usize = 1024 * 1024;
/// The test route takes this much, and this much of a body that starts with `SMALL`
const MOST: usize = 34 * MB;
const MOST_SMALL: usize = 16 * MB;

fn echo(_context: &(), query: &str, body: Vec<u8>) -> FileResponse {
    if query == "wait" {
        std::thread::sleep(Duration::from_secs(30));
    }
    FileResponse {
        status: 200,
        content_type: "application/octet-stream",
        header: Some(("X-Query", query.to_string())),
        body,
    }
}

fn ignored(_context: &(), _query: &str, body: Vec<u8>) -> FileResponse {
    FileResponse {
        status: 200,
        content_type: "text/plain",
        header: None,
        body: body.len().to_string().into_bytes(),
    }
}

fn refused(_context: &(), refusal: FileRefusal) -> FileResponse {
    let status = match refusal {
        FileRefusal::LengthRequired => 411,
        FileRefusal::TooLarge { .. } => 413,
        FileRefusal::FormNotSupported => 415,
        FileRefusal::FormBroken => 400,
    };
    FileResponse {
        status,
        content_type: "text/plain",
        header: None,
        body: format!("{refusal:?}").into_bytes(),
    }
}

fn gate(_context: &(), method: &str, path: &str) -> Option<FileResponse> {
    (method == "POST" && path == "/shops/downtown/orders").then(|| FileResponse {
        status: 409,
        content_type: "text/plain",
        header: None,
        body: b"closed".to_vec(),
    })
}

fn files() -> RestFiles<()> {
    let taken = FileBody::Taken {
        most: MOST as u32,
        most_by_start: Some((b"SMALL", MOST_SMALL as u32)),
        length_required: true,
        takes_form: false,
    };
    RestFiles {
        context: (),
        routes: vec![
            FileRoute {
                method: "POST",
                path: "/v1/form",
                body: FileBody::Taken {
                    most: MOST as u32,
                    most_by_start: Some((b"SMALL", MOST_SMALL as u32)),
                    length_required: true,
                    takes_form: true,
                },
                handle: echo,
            },
            FileRoute {
                method: "POST",
                path: "/v1/file",
                body: taken,
                handle: echo,
            },
            FileRoute {
                method: "POST",
                path: "/v1/button",
                body: FileBody::Ignored,
                handle: ignored,
            },
        ],
        gate,
        refused,
    }
}

/// One server at a time, as one test measures the memory of the whole process
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn with_server(port: u16, check: impl FnOnce()) {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let (group, configurables, responder_thread, _answered) = start_counting_coffee_shop("downtown");
    let address: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let builder = StdRestServerBuilder::<ShopGroup>::new(address).with_files(files());
    let (mut server, ()) = builder
        .build_worker(&FeagiStdThreadSpawner, (group, configurables))
        .expect("REST server starts");

    check();

    let stopping = Instant::now();
    block_on_thread(server.stop()).expect("REST server acknowledges stopping");
    server.join().expect("REST server worker did not panic");
    println!("stop took {:?}", stopping.elapsed());
    assert!(stopping.elapsed() < Duration::from_secs(5));
    responder_thread.join().unwrap();
}

/// Sends a request and gives the status and body of the answer, `None` without one
fn send(port: u16, head: &str, body: &[u8]) -> Option<(u16, Vec<u8>)> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("server accepts connections");
    // The server may answer or close before the whole body is taken
    let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(body));
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
    let end = answer.windows(4).position(|window| window == b"\r\n\r\n")?;
    let status = std::str::from_utf8(&answer[..end]).ok()?.split(' ').nth(1)?.parse().ok()?;
    Some((status, answer.split_off(end + 4)))
}

fn post(port: u16, path: &str, extra: &str, body: &[u8]) -> Option<(u16, Vec<u8>)> {
    send(
        port,
        &format!(
            "POST {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: {}\r\n{extra}\r\n",
            body.len()
        ),
        body,
    )
}

fn status_check(port: u16) -> Option<u16> {
    send(port, "GET /shops/downtown/status HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n", b"").map(|answer| answer.0)
}

#[test]
fn a_long_body_arrives_unchanged() {
    with_server(18760, || {
        let body: Vec<u8> = (0..33 * MB).map(|index| (index % 251) as u8).collect();
        let started = Instant::now();
        let (status, echoed) = post(18760, "/v1/file?a=1", "", &body).unwrap();
        println!("33 MB there and back: {:?}", started.elapsed());
        assert_eq!(status, 200);
        assert!(echoed == body, "{} bytes came back", echoed.len());
        assert!(started.elapsed() < Duration::from_secs(1));
    });
}

#[test]
fn bodies_the_server_refuses() {
    with_server(18761, || {
        let chunked = "POST /v1/file HTTP/1.1\r\nHost: x\r\nConnection: close\r\nTransfer-Encoding: chunked\r\n\r\n";
        assert_eq!(send(18761, chunked, b"3\r\nabc\r\n0\r\n\r\n").unwrap().0, 411);
        assert_eq!(
            send(18761, "POST /v1/file HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n", b"")
                .unwrap()
                .0,
            411
        );
        assert_eq!(
            post(18761, "/v1/file", "Content-Type: multipart/form-data; boundary=x\r\n", b"abc")
                .unwrap()
                .0,
            415
        );
        // A button takes whatever is sent, with or without a length
        let button = post(18761, "/v1/button", "Content-Type: multipart/form-data\r\n", b"{}").unwrap();
        assert_eq!(button, (200, b"0".to_vec()));
        assert_eq!(
            send(18761, &chunked.replace("/v1/file", "/v1/button"), b"2\r\n{}\r\n0\r\n\r\n")
                .unwrap()
                .0,
            200
        );
        // The lower limit counts for a body that starts with its mark
        let mut small = vec![0; MOST_SMALL + 1];
        small[..5].copy_from_slice(b"SMALL");
        let answer = post(18761, "/v1/file", "", &small).unwrap();
        assert_eq!(answer.0, 413);
        assert!(String::from_utf8_lossy(&answer.1).contains(&MOST_SMALL.to_string()));
        small[0] = b's';
        assert_eq!(post(18761, "/v1/file", "", &small).unwrap().0, 200);
        // In a form the lower limit counts by the start of the file
        let in_form = |file: &[u8]| {
            let body = [
                b"--x\r\nContent-Disposition: form-data; name=\"file\"\r\n\r\n".as_slice(),
                file,
                b"\r\n--x--\r\n",
            ]
            .concat();
            post(18761, "/v1/form", "Content-Type: multipart/form-data; boundary=x\r\n", &body).unwrap()
        };
        assert_eq!(in_form(&small), (200, small.clone()));
        small[0] = b'S';
        assert_eq!(in_form(&small).0, 413);
        // The gate is asked first, and the generated routes stay as they were
        assert_eq!(
            post(18761, "/shops/downtown/orders", "", br#"{"drink":1,"size":3}"#).unwrap(),
            (409, b"closed".to_vec())
        );
        assert_eq!(status_check(18761), Some(200));
    });
}

#[test]
fn a_body_over_its_limit_is_not_kept() {
    with_server(18762, || {
        let length = MOST + MB;
        let mut stream = TcpStream::connect(("127.0.0.1", 18762)).unwrap();
        write!(
            stream,
            "POST /v1/file HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: {length}\r\n\r\n"
        )
        .unwrap();
        let piece = [7u8; 4096];
        std::thread::sleep(Duration::from_millis(100));
        let held = HELD.load(Ordering::Relaxed);
        MOST_HELD.store(held, Ordering::Relaxed);
        for _ in 0..length / piece.len() {
            stream.write_all(&piece).unwrap();
        }
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let grew = MOST_HELD.load(Ordering::Relaxed) - held;
        println!("memory grew by {grew} bytes for a body of {length}");
        assert!(answer.starts_with("HTTP/1.1 413"), "{answer}");
        assert!(grew < MB);

        // Far over the limit: no answer
        let far = format!("POST /v1/file HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n", 4 * MOST + 1);
        assert_eq!(send(18762, &far, &piece), None);
        assert_eq!(status_check(18762), Some(200));
    });
}

#[test]
#[ignore = "takes 30 s"]
fn a_waiting_request_holds_up_nothing() {
    with_server(18763, || {
        let waiting = std::thread::spawn(|| post(18763, "/v1/file?wait", "", b"x").map(|answer| answer.0));
        std::thread::sleep(Duration::from_millis(200));
        let mut slowest = Duration::ZERO;
        for _ in 0..1000 {
            let started = Instant::now();
            assert_eq!(status_check(18763), Some(200));
            slowest = slowest.max(started.elapsed());
        }
        println!("slowest of 1000 calls while a request waits: {slowest:?}");
        assert!(slowest < Duration::from_millis(150));
        assert_eq!(waiting.join().unwrap(), Some(200));
    });
}

#[test]
#[ignore = "takes a minute"]
fn idle_connections_fail_no_call() {
    with_server(18764, || {
        let started = Instant::now();
        let mut calls = 0;
        let mut slowest = Duration::ZERO;
        let mut idle = Vec::new();
        while started.elapsed() < Duration::from_secs(60) {
            // The server closes idle ones, so they are opened again
            idle.retain(|stream: &TcpStream| {
                let mut byte = [0];
                matches!(stream.peek(&mut byte), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
            });
            while idle.len() < 100 {
                let stream = TcpStream::connect(("127.0.0.1", 18764)).unwrap();
                stream.set_nonblocking(true).unwrap();
                idle.push(stream);
            }
            let call = Instant::now();
            assert_eq!(status_check(18764), Some(200));
            slowest = slowest.max(call.elapsed());
            calls += 1;
        }
        println!("{calls} calls beside 100 idle connections, none failed, slowest {slowest:?}");
        drop(idle);
    });
}
