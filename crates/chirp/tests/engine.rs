//! The engine against a server on this machine: what it sends, what it brings back, and what it
//! does with redirects, cookies, timeouts and cancellation.

mod support;

use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use support::{Reply, Server};
use vireo_chirp::{
    Cancel, Dynamic, Event, Header, Options, ProxyMode, Request, SendError, Session, Variables,
    prepare, send, spawn,
};

/// Options that never look at the environment's proxy.
fn options() -> Options {
    Options {
        proxy: ProxyMode::Direct,
        timeout: Duration::from_secs(10),
        ..Options::default()
    }
}

fn prepared(request: &Request) -> vireo_chirp::Prepared {
    let mut dynamic = Dynamic::new();
    prepare(
        request,
        &mut vireo_chirp::Context {
            variables: &Variables::default(),
            dynamic: &mut dynamic,
            directory: None,
            confine: None,
        },
    )
    .expect("a request that can be prepared")
}

fn run(
    session: &Session,
    request: &Request,
    options: &Options,
) -> Result<vireo_chirp::Response, SendError> {
    send(
        session,
        &prepared(request),
        options,
        &Cancel::default(),
        &mut |_| {},
    )
}

fn post(url: &str, body: &str) -> Request {
    Request {
        method: "POST".to_owned(),
        url: url.to_owned(),
        body: body.to_owned(),
        ..Request::default()
    }
}

#[test]
fn a_get_brings_back_the_status_headers_and_body() {
    let server = Server::start(|_| {
        Reply::ok("hello")
            .header("X-Thing", "1")
            .header("content-type", "text/plain")
    });
    let response = run(
        &Session::default(),
        &Request::get(server.url("/a?b=1")),
        &options(),
    )
    .unwrap();
    assert_eq!(response.head.status, 200);
    assert_eq!(response.head.reason, "OK");
    assert_eq!(response.head.version, "HTTP/1.1");
    assert_eq!(response.body, b"hello");
    assert_eq!(response.head.header("x-thing"), Some("1"));
    assert!(response.head.headers.iter().any(|h| h.name == "X-Thing"));
    assert!(!response.truncated && response.interrupted.is_none());
    assert!(response.elapsed >= response.head.elapsed);
    let seen = &server.seen()[0];
    assert_eq!(
        (seen.method.as_str(), seen.path.as_str()),
        ("GET", "/a?b=1")
    );
    assert!(
        seen.header("user-agent")
            .is_some_and(|agent| agent.starts_with("Vireo/"))
    );
}

#[test]
fn a_post_sends_its_headers_and_body() {
    let server = Server::start(|seen| Reply::ok(&String::from_utf8_lossy(&seen.body)));
    let mut request = post(&server.url("/users"), "{\"a\":1}");
    request
        .headers
        .push(Header::new("Content-Type", "application/json"));
    request.headers.push(Header::new("X-Custom", "yes"));
    let response = run(&Session::default(), &request, &options()).unwrap();
    assert_eq!(response.body, b"{\"a\":1}");
    let seen = &server.seen()[0];
    assert_eq!(seen.method, "POST");
    assert_eq!(seen.header("content-type"), Some("application/json"));
    assert_eq!(seen.header("x-custom"), Some("yes"));
    assert_eq!(seen.header("content-length"), Some("7"));
}

#[test]
fn error_statuses_are_answers() {
    let server = Server::start(|_| Reply::status(404).header("content-type", "text/plain"));
    let response = run(
        &Session::default(),
        &Request::get(server.url("/")),
        &options(),
    )
    .unwrap();
    assert_eq!(response.head.status, 404);
    assert_eq!(response.head.reason, "Not Found");
}

#[test]
fn unusual_methods_and_a_head_without_a_body() {
    let server = Server::start(|seen| Reply::ok("x").header("X-Method", &seen.method));
    let mut propfind = Request::get(server.url("/"));
    propfind.method = "PROPFIND".to_owned();
    let response = run(&Session::default(), &propfind, &options()).unwrap();
    assert_eq!(response.head.header("x-method"), Some("PROPFIND"));
    let mut head = Request::get(server.url("/"));
    head.method = "HEAD".to_owned();
    let response = run(&Session::default(), &head, &options()).unwrap();
    assert_eq!(response.head.status, 200);
    assert_eq!(response.body, b"");
}

#[test]
fn redirects_are_followed_and_listed() {
    let server = Server::start(|seen| match seen.path.as_str() {
        "/a" => Reply::redirect(302, "/b"),
        "/b" => Reply::redirect(301, "c?x=1"),
        _ => Reply::ok(&seen.path),
    });
    let response = run(
        &Session::default(),
        &Request::get(server.url("/a")),
        &options(),
    )
    .unwrap();
    assert_eq!(response.body, b"/c?x=1");
    assert_eq!(response.head.hops.len(), 2);
    assert_eq!(
        (
            response.head.hops[0].status,
            response.head.hops[0].location.as_str()
        ),
        (302, "/b")
    );
    assert!(response.head.url.ends_with("/c?x=1"));
}

#[test]
fn a_redirect_is_the_answer_when_they_are_not_followed() {
    let server = Server::start(|_| Reply::redirect(302, "/elsewhere"));
    let mut request = Request::get(server.url("/a"));
    request.settings.follow_redirects = Some(false);
    let response = run(&Session::default(), &request, &options()).unwrap();
    assert_eq!(response.head.status, 302);
    assert_eq!(response.head.header("location"), Some("/elsewhere"));
    assert_eq!(server.seen().len(), 1);
    // The option does the same for every request.
    let off = Options {
        follow_redirects: false,
        ..options()
    };
    let response = run(&Session::default(), &Request::get(server.url("/a")), &off).unwrap();
    assert_eq!(response.head.status, 302);
}

#[test]
fn a_redirect_turns_a_post_into_a_get_unless_it_keeps_the_method() {
    let server = Server::start(|seen| match seen.path.as_str() {
        "/see" => Reply::redirect(302, "/landed"),
        "/keep" => Reply::redirect(307, "/landed"),
        _ => Reply::ok(&format!("{} {}", seen.method, seen.body.len())),
    });
    let mut request = post(&server.url("/see"), "payload");
    request
        .headers
        .push(Header::new("Content-Type", "text/plain"));
    let response = run(&Session::default(), &request, &options()).unwrap();
    assert_eq!(response.body, b"GET 0");
    let last = server.seen().pop().unwrap();
    assert!(last.header("content-type").is_none());
    let mut request = post(&server.url("/keep"), "payload");
    request
        .headers
        .push(Header::new("Content-Type", "text/plain"));
    let response = run(&Session::default(), &request, &options()).unwrap();
    assert_eq!(response.body, b"POST 7");
}

#[test]
fn credentials_do_not_follow_a_redirect_to_another_server() {
    let other = Server::start(|seen| Reply::ok(seen.header("authorization").unwrap_or("none")));
    let target = other.url("/in");
    let server = Server::start(move |_| Reply::redirect(302, &target));
    let mut request = Request::get(server.url("/out"));
    request
        .headers
        .push(Header::new("Authorization", "Bearer secret"));
    let response = run(&Session::default(), &request, &options()).unwrap();
    assert_eq!(response.body, b"none");
    assert_eq!(
        server.seen()[0].header("authorization"),
        Some("Bearer secret")
    );
    // The same server keeps them.
    let own = Server::start(|seen| match seen.path.as_str() {
        "/out" => Reply::redirect(302, "/in"),
        _ => Reply::ok(seen.header("authorization").unwrap_or("none")),
    });
    let mut request = Request::get(own.url("/out"));
    request
        .headers
        .push(Header::new("Authorization", "Bearer secret"));
    assert_eq!(
        run(&Session::default(), &request, &options()).unwrap().body,
        b"Bearer secret"
    );
}

#[test]
fn redirects_that_never_end_are_an_error() {
    let server = Server::start(|_| Reply::redirect(302, "/again"));
    let limited = Options {
        max_redirects: 3,
        ..options()
    };
    let error = run(
        &Session::default(),
        &Request::get(server.url("/")),
        &limited,
    )
    .unwrap_err();
    assert_eq!(error, SendError::TooManyRedirects(3));
    assert_eq!(server.seen().len(), 4);
}

#[test]
fn cookies_set_by_the_server_come_back_within_the_session() {
    let server = Server::start(|seen| match seen.path.as_str() {
        "/login" => Reply::ok("in").header("Set-Cookie", "sid=abc; Path=/; HttpOnly"),
        _ => Reply::ok(seen.header("cookie").unwrap_or("no cookie")),
    });
    let session = Session::default();
    run(&session, &Request::get(server.url("/login")), &options()).unwrap();
    assert_eq!(session.cookies()[0].name, "sid");
    let response = run(&session, &Request::get(server.url("/me")), &options()).unwrap();
    assert_eq!(response.body, b"sid=abc");
    // Another session has none; a request can leave the jar alone; the jar can be emptied.
    let fresh = run(
        &Session::default(),
        &Request::get(server.url("/me")),
        &options(),
    )
    .unwrap();
    assert_eq!(fresh.body, b"no cookie");
    let mut bare = Request::get(server.url("/me"));
    bare.settings.use_cookies = Some(false);
    assert_eq!(run(&session, &bare, &options()).unwrap().body, b"no cookie");
    session.clear_cookies();
    assert_eq!(
        run(&session, &Request::get(server.url("/me")), &options())
            .unwrap()
            .body,
        b"no cookie"
    );
}

#[test]
fn cookies_are_kept_across_the_redirects_of_a_request() {
    let server = Server::start(|seen| match seen.path.as_str() {
        "/start" => Reply::redirect(302, "/next").header("Set-Cookie", "hop=1"),
        _ => Reply::ok(seen.header("cookie").unwrap_or("none")),
    });
    let response = run(
        &Session::default(),
        &Request::get(server.url("/start")),
        &options(),
    )
    .unwrap();
    assert_eq!(response.body, b"hop=1");
}

#[test]
fn a_slow_server_times_out() {
    let server = Server::start(|_| Reply {
        stall: Some(Duration::from_millis(1500)),
        ..Reply::ok("late")
    });
    let quick = Options {
        timeout: Duration::from_millis(300),
        ..options()
    };
    let started = Instant::now();
    let error = run(&Session::default(), &Request::get(server.url("/")), &quick).unwrap_err();
    assert!(matches!(error, SendError::Timeout(_)), "{error:?}");
    assert!(started.elapsed() < Duration::from_millis(1400));
    // A request can ask for more time than the options give it.
    let mut patient = Request::get(server.url("/"));
    patient.settings.timeout = Some(Duration::from_secs(5));
    assert_eq!(
        run(&Session::default(), &patient, &quick).unwrap().body,
        b"late"
    );
}

#[test]
fn a_server_that_is_not_there_is_said_so() {
    let address = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap()
    };
    let error = run(
        &Session::default(),
        &Request::get(format!("http://{address}/")),
        &options(),
    )
    .unwrap_err();
    match error {
        SendError::Connection(message) => assert!(message.contains("refused"), "{message}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_header_without_a_name_is_refused_before_it_is_sent() {
    let server = Server::start(|_| Reply::ok("x"));
    let mut request = Request::get(server.url("/"));
    request.headers.push(Header::new("Bad Name", "x"));
    let error = run(&Session::default(), &request, &options()).unwrap_err();
    assert!(matches!(error, SendError::Invalid(_)), "{error:?}");
    assert!(server.seen().is_empty());
}

#[test]
fn a_body_over_the_limit_is_cut_and_said_so() {
    let server = Server::start(|_| Reply::ok(&"x".repeat(100_000)));
    let small = Options {
        max_body: 40_000,
        ..options()
    };
    let response = run(&Session::default(), &Request::get(server.url("/")), &small).unwrap();
    assert!(response.truncated);
    assert_eq!(response.body.len(), 40_000);
}

#[test]
fn a_request_cancelled_before_it_starts_sends_nothing() {
    let server = Server::start(|_| Reply::ok("x"));
    let cancel = Cancel::default();
    cancel.cancel();
    let error = send(
        &Session::default(),
        &prepared(&Request::get(server.url("/"))),
        &options(),
        &cancel,
        &mut |_| {},
    )
    .unwrap_err();
    assert_eq!(error, SendError::Cancelled);
    assert!(server.seen().is_empty());
}

#[test]
fn a_stream_of_events_arrives_piece_by_piece_and_can_be_cancelled() {
    let server = Server::start(|_| Reply {
        trickle: (0..50)
            .map(|number| {
                (
                    format!("data: {number}\n\n").into_bytes(),
                    Duration::from_millis(40),
                )
            })
            .collect(),
        ..Reply::ok("").header("Content-Type", "text/event-stream")
    });
    let (sender, receiver) = mpsc::channel();
    let cancel = spawn(
        Arc::new(Session::default()),
        prepared(&Request::get(server.url("/events"))),
        options(),
        move |event| {
            let _ = sender.send(event);
        },
    );
    let mut seen_head = false;
    let mut text = String::new();
    let response = loop {
        match receiver.recv_timeout(Duration::from_secs(5)).unwrap() {
            Event::Head(head) => {
                assert!(head.is_event_stream());
                seen_head = true;
            }
            Event::Chunk(chunk) => {
                text.push_str(&String::from_utf8_lossy(&chunk));
                if text.contains("data: 2\n") {
                    cancel.cancel();
                }
            }
            Event::Done(result) => break result.unwrap(),
        }
    };
    assert!(seen_head);
    assert!(text.starts_with("data: 0\n\n"));
    assert_eq!(response.interrupted.as_deref(), Some("Cancelled"));
    assert!(response.body.starts_with(b"data: 0"));
    // What arrived before the cancel was kept, and the rest was not waited for.
    assert!(response.body.len() < 50 * 10);
}

#[test]
fn a_stream_is_not_held_to_the_timeout_of_a_request() {
    let server = Server::start(|_| Reply {
        trickle: (0..8)
            .map(|number| {
                (
                    format!("data: {number}\n\n").into_bytes(),
                    Duration::from_millis(100),
                )
            })
            .collect(),
        ..Reply::ok("").header("Content-Type", "text/event-stream")
    });
    let short = Options {
        timeout: Duration::from_millis(400),
        ..options()
    };
    let mut request = Request::get(server.url("/events"));
    request
        .headers
        .push(Header::new("Accept", "text/event-stream"));
    let response = run(&Session::default(), &request, &short).unwrap();
    assert!(response.interrupted.is_none(), "{:?}", response.interrupted);
    assert!(String::from_utf8_lossy(&response.body).contains("data: 7"));
}
