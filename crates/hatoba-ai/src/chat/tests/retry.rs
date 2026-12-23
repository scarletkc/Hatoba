use std::net::TcpListener;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

use super::*;
use crate::provider::http_client_through;
use crate::test_support::{skip, sse_data};

fn chunk(delta: Value) -> Value {
    json!({"choices": [{"index": 0, "delta": delta}]})
}

fn hello() -> ResponseTemplate {
    sse_data(&[
        chunk(json!({"content": "Hello"})),
        json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]}),
    ])
}

/// A stream that ends before the response is complete.
fn cut(deltas: &[Value]) -> ResponseTemplate {
    sse(&deltas
        .iter()
        .map(|d| format!("data: {}\n\n", chunk(d.clone())))
        .collect::<String>())
}

/// Answers with each of `responses` once, and then with "Hello".
async fn server(responses: Vec<ResponseTemplate>) -> MockServer {
    let server = MockServer::start().await;
    for response in responses {
        Mock::given(method("POST"))
            .respond_with(response)
            .up_to_n_times(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("POST"))
        .respond_with(hello())
        .mount(&server)
        .await;
    server
}

struct Ran {
    result: Result<AssistantEntry, ChatError>,
    events: Vec<StreamEvent>,
}

impl Ran {
    fn waits(&self) -> Vec<Retrying> {
        self.events
            .iter()
            .filter_map(|e| match e {
                StreamEvent::Retrying(next) => Some(next.clone()),
                _ => None,
            })
            .collect()
    }

    fn cause(&self) -> Cause {
        self.result.as_ref().unwrap_err().cause
    }
}

/// Jumps over each wait once it has started, after `on_wait` with its number.
async fn run_through(
    http: &reqwest::Client,
    provider: &ProviderConfig,
    output: Output,
    mut on_wait: impl FnMut(usize),
) -> Ran {
    let (model, entries) = (ModelSpec::new("m"), [AiEntry::user(1, "hi")]);
    let req = request(&model, &entries, &[]);
    let route = || Ok((http.clone(), provider.clone()));
    let cancel = CancellationToken::new();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut events = Vec::new();
    let mut on_event = |event: StreamEvent| {
        if let StreamEvent::Retrying(next) = &event {
            tx.send(next.wait).unwrap();
        }
        events.push(event);
    };
    let waits = async {
        let mut n = 0;
        loop {
            let wait = rx.recv().await.unwrap();
            n += 1;
            on_wait(n);
            skip(wait).await;
        }
    };
    let result = tokio::select! {
        result = stream_chat_retrying(&route, &req, output, &cancel, &mut on_event) => result,
        () = waits => unreachable!(),
    };
    Ran { result, events }
}

async fn run_with(responses: Vec<ResponseTemplate>, output: Output) -> (Ran, usize) {
    let server = server(responses).await;
    let provider = provider(&server, Protocol::ChatCompletions);
    let ran = run_through(&http_client(), &provider, output, |_| {}).await;
    (ran, bodies(&server).await.len())
}

fn status(code: u16) -> ResponseTemplate {
    ResponseTemplate::new(code).set_body_json(json!({"error": {"message": "No"}}))
}

#[tokio::test]
async fn a_passing_failure_is_sent_again() {
    for (code, cause) in [
        (408, Cause::Provider),
        (429, Cause::RateLimit),
        (500, Cause::Provider),
        (529, Cause::Provider),
    ] {
        let (ran, requests) = run_with(vec![status(code)], Output::Shown).await;
        let [next] = &ran.waits()[..] else {
            panic!("one retry of a {code}: {:?}", ran.events);
        };
        assert_eq!(
            (next.cause, next.error.status(), next.attempt),
            (cause, Some(code), Some(2))
        );
        assert!(
            (Duration::from_millis(750)..=Duration::from_secs(1)).contains(&next.wait),
            "{:?}",
            next.wait
        );
        assert_eq!(ran.result.unwrap().text, "Hello");
        assert_eq!(requests, 2);
    }
}

#[tokio::test]
async fn it_gives_up_after_ten_attempts() {
    let (ran, requests) = run_with(vec![status(503); 12], Output::Shown).await;
    assert_eq!(requests, 10);
    assert_eq!(ran.cause(), Cause::Provider);
    let waits = ran.waits();
    let attempts: Vec<_> = waits.iter().map(|w| w.attempt.unwrap()).collect();
    assert_eq!(attempts, (2..=10).collect::<Vec<_>>());
    for (next, longest) in waits.iter().zip([1, 2, 4, 8, 16, 32, 60, 60, 60]) {
        let longest = Duration::from_secs(longest);
        assert!(
            next.wait <= longest && next.wait >= longest.mul_f64(0.75),
            "{next:?}"
        );
    }
}

#[tokio::test]
async fn the_wait_a_provider_asks_for_is_kept() {
    for (name, value, seconds) in [
        ("retry-after", "30", 30.0),
        ("retry-after", "Wed, 21 Oct 2026 07:28:40 GMT", 40.0),
        ("retry-after-ms", "1500", 1.5),
    ] {
        let refusal = status(429)
            .insert_header("date", "Wed, 21 Oct 2026 07:28:00 GMT")
            .insert_header(name, value);
        let (ran, _) = run_with(vec![refusal], Output::Shown).await;
        let waits: Vec<_> = ran.waits().iter().map(|w| w.wait).collect();
        assert_eq!(waits, [Duration::from_secs_f64(seconds)], "{name}: {value}");
        assert!(ran.result.is_ok());
    }
    // Hours are not waited out in silence.
    let refusal = status(429).insert_header("retry-after", "7200");
    let (ran, requests) = run_with(vec![refusal], Output::Shown).await;
    assert_eq!((ran.cause(), requests), (Cause::RateLimit, 1));
}

#[tokio::test]
async fn a_lasting_failure_is_not_sent_again() {
    let quota = ResponseTemplate::new(429)
        .set_body_json(json!({"error": {"message": "No", "code": "insufficient_quota"}}));
    for (refusal, cause) in [
        (status(400), Cause::Other),
        (status(401), Cause::Access),
        (status(403), Cause::Access),
        (status(404), Cause::Other),
        (status(409), Cause::Other),
        (quota, Cause::Quota),
    ] {
        let (ran, requests) = run_with(vec![refusal], Output::Shown).await;
        assert_eq!((ran.cause(), requests), (cause, 1));
        assert!(ran.waits().is_empty());
    }
}

#[tokio::test]
async fn a_response_the_user_saw_in_part_is_not_asked_for_again() {
    // Nothing shown yet: a tool call shows once its arguments are complete.
    let unseen = json!({"tool_calls": [{"index": 0, "id": "c", "function": {"name": "f"}}]});
    for unseen in [vec![], vec![unseen]] {
        let (ran, requests) = run_with(vec![cut(&unseen)], Output::Shown).await;
        assert_eq!(ran.waits()[0].cause, Cause::Network);
        assert_eq!(requests, 2);
        assert_eq!(ran.result.unwrap().text, "Hello");
    }
    for seen in [json!({"content": "Hel"}), json!({"reasoning": "Hm"})] {
        let (ran, requests) = run_with(vec![cut(std::slice::from_ref(&seen))], Output::Shown).await;
        assert_eq!((ran.cause(), requests), (Cause::Network, 1));
        assert_eq!(ran.events.len(), 1);
        // A summary is not shown while it is written.
        let (ran, requests) =
            run_with(vec![cut(std::slice::from_ref(&seen))], Output::Hidden).await;
        assert_eq!(ran.result.unwrap().text, "Hello");
        assert_eq!(requests, 2);
        // A side question says only that the model thinks.
        let hidden = seen.get("reasoning").is_some();
        let (ran, requests) = run_with(vec![cut(&[seen])], Output::WithoutReasoning).await;
        assert_eq!(
            (ran.result.is_ok(), requests),
            (hidden, 1 + usize::from(hidden))
        );
    }
}

#[tokio::test]
async fn a_stalled_stream_is_sent_again_twice() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let route = || {
        let provider = crate::test_support::provider(Protocol::ChatCompletions, &*base_url, KEY);
        Ok((http_client(), provider))
    };
    let (model, entries) = (ModelSpec::new("m"), [AiEntry::user(1, "hi")]);
    let req = request(&model, &entries, &[]);
    let cancel = CancellationToken::new();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut on_event = |event: StreamEvent| {
        if let StreamEvent::Retrying(next) = event {
            tx.send(next).unwrap();
        }
    };
    let run = stream_chat_retrying(&route, &req, Output::Shown, &cancel, &mut on_event);
    let mut attempts = Vec::new();
    let stall = async {
        let mut open = Vec::new();
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let _ = socket.read(&mut [0u8; 4096]).await.unwrap();
            let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\n";
            socket.write_all(head.as_bytes()).await.unwrap();
            open.push(socket);
            // The client reads the head and waits for more.
            tokio::time::sleep(Duration::from_millis(200)).await;
            skip(Duration::from_secs(301)).await;
            let next = rx.recv().await.unwrap();
            attempts.push((next.attempt, next.attempts));
            skip(next.wait).await;
        }
    };
    let result = tokio::select! {
        result = run => result,
        () = stall => unreachable!(),
    };
    assert_eq!(result.unwrap_err().cause, Cause::Network);
    assert_eq!(attempts, [(Some(2), 3), (Some(3), 3)]);
}

#[tokio::test]
async fn each_attempt_goes_where_the_settings_say_by_then() {
    let server = server(Vec::new()).await;
    let used = std::sync::atomic::AtomicUsize::new(0);
    let route = || {
        let mut provider = provider(&server, Protocol::ChatCompletions);
        if used.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0 {
            // Nothing listens there.
            provider.base_url = "http://127.0.0.1:1".into();
        }
        Ok((http_client(), provider))
    };
    let (model, entries) = (ModelSpec::new("m"), [AiEntry::user(1, "hi")]);
    let mut waits = Vec::new();
    let reply = stream_chat_retrying(
        &route,
        &request(&model, &entries, &[]),
        Output::Shown,
        &CancellationToken::new(),
        &mut |event| {
            if let StreamEvent::Retrying(next) = event {
                waits.push(next);
            }
        },
    )
    .await;
    assert_eq!(reply.unwrap().text, "Hello");
    let [next] = &waits[..] else {
        panic!("{waits:?}");
    };
    assert!(
        next.error
            .detail()
            .starts_with("could not connect to the server: "),
        "{next:?}"
    );
}

#[tokio::test]
async fn no_connection_uses_up_no_attempt() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let provider =
        crate::test_support::provider(Protocol::ChatCompletions, format!("http://{address}"), KEY);
    // The server comes up during the twelfth wait, and refuses once.
    let (up, mut answering) = mpsc::unbounded_channel();
    let http = http_client();
    let run = run_through(&http, &provider, Output::Shown, move |n| {
        if n == 12 {
            let server = std::net::TcpListener::bind(address).unwrap();
            up.send(server).unwrap();
        }
    });
    let serve = async {
        let listener = answering.recv().await.unwrap();
        let server = MockServer::builder().listener(listener).start().await;
        Mock::given(method("POST"))
            .respond_with(status(529))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .respond_with(hello())
            .mount(&server)
            .await;
        server
    };
    let (ran, _server) = tokio::join!(run, serve);
    let waits = ran.waits();
    let (offline, online) = waits.split_at(12);
    let seconds: Vec<_> = offline.iter().map(|w| w.wait.as_secs()).collect();
    assert_eq!(seconds, [1, 2, 4, 8, 16, 32, 60, 60, 60, 60, 60, 60]);
    assert!(
        offline
            .iter()
            .all(|w| w.attempt.is_none() && w.cause == Cause::Network)
    );
    assert_eq!(
        online.iter().map(|w| w.attempt).collect::<Vec<_>>(),
        [Some(2)]
    );
    assert_eq!(ran.result.unwrap().text, "Hello");
}

/// Answers every `CONNECT` with `status`.
async fn proxy(status: &'static str) -> reqwest::Proxy {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let _ = socket.read(&mut [0u8; 4096]).await.unwrap();
            let answer = format!("HTTP/1.1 {status}\r\ncontent-length: 0\r\n\r\n");
            socket.write_all(answer.as_bytes()).await.unwrap();
        }
    });
    reqwest::Proxy::all(url).unwrap()
}

/// A SOCKS5 proxy that answers each message with the next of `replies`.
async fn socks_proxy(sign_in: &str, replies: &'static [&'static [u8]]) -> reqwest::Proxy {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("socks5h://{sign_in}{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            for reply in replies {
                let _ = socket.read(&mut [0u8; 512]).await.unwrap();
                socket.write_all(reply).await.unwrap();
            }
        }
    });
    reqwest::Proxy::all(url).unwrap()
}

#[tokio::test]
async fn a_socks_proxy_that_refuses_is_not_tried_again() {
    const NO_SIGN_IN: &[u8] = &[5, 0];
    const SIGN_IN: &[u8] = &[5, 2];
    let provider =
        crate::test_support::provider(Protocol::ChatCompletions, "https://provider.invalid", KEY);
    let cases: [(&str, &'static [&'static [u8]], &str); 4] = [
        (
            "ops:wrong@",
            &[SIGN_IN, &[1, 1]],
            "credentials not accepted",
        ),
        (
            "ops:pw@",
            &[&[5, 0xff]],
            "server does not support user/pass authentication",
        ),
        (
            "ops:pw@",
            &[NO_SIGN_IN],
            "server implements authentication incorrectly",
        ),
        (
            "",
            &[NO_SIGN_IN, &[5, 2, 0, 1, 0, 0, 0, 0, 0, 0]],
            "connection not allowed",
        ),
    ];
    for (sign_in, replies, says) in cases {
        let http = http_client_through(Some(socks_proxy(sign_in, replies).await));
        let run = run_through(&http, &provider, Output::Shown, |n| {
            assert!(n < 3, "{says}: tried again");
        });
        let failure = run.await.result.unwrap_err();
        assert!(
            matches!(&failure.error, AiError::Setup(message) if message.ends_with(says)),
            "{failure:?}"
        );
    }
}

#[tokio::test]
async fn a_connection_that_cannot_work_as_set_up_is_not_tried_again() {
    // The server speaks no TLS.
    let server = MockServer::start().await;
    let mut provider = provider(&server, Protocol::ChatCompletions);
    provider.base_url = provider.base_url.replace("http://", "https://");
    let ran = run_through(&http_client(), &provider, Output::Shown, |_| {}).await;
    let failure = ran.result.unwrap_err();
    assert!(matches!(failure.error, AiError::Setup(_)), "{failure:?}");
    assert_eq!((failure.cause, ran.events.len()), (Cause::Network, 0));

    let http = http_client_through(Some(proxy("407 Proxy Authentication Required").await));
    provider.base_url = "https://provider.invalid".into();
    let ran = run_through(&http, &provider, Output::Shown, |_| {}).await;
    let failure = ran.result.unwrap_err();
    assert!(matches!(failure.error, AiError::Setup(_)), "{failure:?}");
    assert!(ran.events.is_empty());

    // The proxy answers but cannot reach the provider, which may pass or not.
    let http = http_client_through(Some(proxy("502 Bad Gateway").await));
    let ran = run_through(&http, &provider, Output::Shown, |_| {}).await;
    assert_eq!(ran.waits().len(), 9);
}

#[tokio::test]
async fn a_cancel_ends_the_wait_at_once() {
    let server = server(vec![status(529).insert_header("retry-after", "120")]).await;
    let (model, entries) = (ModelSpec::new("m"), [AiEntry::user(1, "hi")]);
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    let started = Instant::now();
    let result = stream_chat_retrying(
        &|| Ok((http_client(), provider(&server, Protocol::ChatCompletions))),
        &request(&model, &entries, &[]),
        Output::Shown,
        &cancel,
        &mut |event| {
            assert!(matches!(event, StreamEvent::Retrying(_)));
            stop.cancel();
        },
    )
    .await;
    assert_eq!(result.unwrap_err().error, AiError::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(60));
    assert_eq!(bodies(&server).await.len(), 1);
}
