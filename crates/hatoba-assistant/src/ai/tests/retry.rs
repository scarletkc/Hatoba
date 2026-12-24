use hatoba_ai::test_support::{skip, sse as raw_sse, sse_events};
use tokio::sync::mpsc;

use super::*;
use crate::dto::AiRetry;
use crate::error::AiErrorCause;

fn overloaded() -> ResponseTemplate {
    ResponseTemplate::new(529)
        .insert_header("retry-after", "120")
        .set_body_json(json!({"error": {"message": "Overloaded"}}))
}

fn overloaded_wait() -> AiRetry {
    AiRetry {
        cause: AiErrorCause::Provider,
        status: Some(529),
        message: "Overloaded".into(),
        wait_ms: 120_000,
        attempt: Some(2),
        attempts: 10,
    }
}

/// Streams `text` and breaks off.
fn broken_off(text: &str) -> ResponseTemplate {
    raw_sse(format!("data: {}\n\n", text_delta(text)))
}

/// Makes the turn read what its conversation's entries gained since, which is nothing.
fn change_elsewhere(f: &Fixture) {
    let mut v = lock(&f.vault);
    let other = Item::AiConversation(AiConversation::default());
    let other = v.put(None, other).unwrap();
    append(&mut v, &other, &AiEntry::user(1, "hi")).unwrap();
}

/// A conversation whose only reply broke off.
fn cut_off_conversation(f: &Fixture) -> String {
    let mut v = lock(&f.vault);
    let conv = v
        .put(None, Item::AiConversation(AiConversation::default()))
        .unwrap();
    append(&mut v, &conv, &AiEntry::user(1, "check the disk")).unwrap();
    let cut_off = AssistantEntry {
        text: "The disk is 4".into(),
        finish: Finish::Length,
        interrupted: true,
        ..AssistantEntry::default()
    };
    append(&mut v, &conv, &AiEntry::assistant(2, cut_off)).unwrap();
    conv
}

impl Sink {
    async fn retrying(&self) {
        let retrying = AiTurnEvent::Retrying {
            retry: overloaded_wait(),
        };
        self.until("retrying", |e| e.contains(&retrying)).await;
    }
}

#[tokio::test]
async fn an_overloaded_provider_is_asked_again_within_the_turn() {
    let f = Fixture::new(vec![overloaded(), answer("Hello.")]).await;
    let (started, sink) = f.send(None, "hi").await;
    let conv = started.conversation.id;
    sink.retrying().await;
    assert_eq!(f.manager.unfinished(), [conv.as_str()]);
    assert_eq!(f.requests().await.len(), 1);
    skip(Duration::from_secs(120)).await;
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;
    assert_eq!(
        kinds(&sink.events()),
        [
            "opened",
            "request_started",
            "retrying",
            "text",
            "usage",
            "entry",
            "done",
            "turn_ended"
        ]
    );
    let entries = f.entries(&conv);
    assert_eq!(entries.len(), 2);
    assert!(matches!(&entries[1].body, EntryBody::Assistant(a) if a.text == "Hello."));
}

#[tokio::test]
async fn a_stop_or_the_lock_ends_the_wait_and_keeps_that_it_was_stopped() {
    for lock_vault in [false, true] {
        let f = Fixture::new(vec![overloaded(), answer("Too late.")]).await;
        let (started, sink) = f.send(None, "hi").await;
        let conv = started.conversation.id;
        sink.retrying().await;
        let before = Instant::now();
        if lock_vault {
            let mut v = lock(&f.vault);
            f.manager.stop_all(&mut v);
            v.lock();
        } else {
            f.manager.stop(&f.vault, f.env.as_ref(), &conv).await;
        }
        assert_eq!(sink.ended().await, AiTurnEndReason::Stopped);
        assert!(before.elapsed() < Duration::from_secs(60));
        assert!(!f.manager.is_running(&conv));
        assert!(sink.errors().is_empty());
        if lock_vault {
            lock(&f.vault).unlock(PW).unwrap();
        }
        let entries = f.entries(&conv);
        assert_eq!(entries.len(), 2);
        assert!(matches!(
            &entries[1].body,
            EntryBody::Assistant(a) if a.text.is_empty() && a.interrupted && a.finish == Finish::Stop
        ));
        assert_eq!(f.requests().await.len(), 1);
    }
}

#[tokio::test]
async fn a_reply_that_breaks_off_records_that_its_terminal_was_disconnected() {
    let f = Fixture::new(vec![broken_off("The disk is 4")]).await;
    let disconnected = AiTurnContext {
        session_id: None,
        ..f.context()
    };
    let (started, sink) = f.send_with(None, "check the disk", disconnected).await;
    assert_eq!(sink.ended().await, AiTurnEndReason::Error);
    let entries = f.entries(&started.conversation.id);
    assert!(
        matches!(&entries[1].body, EntryBody::Assistant(a) if a.interrupted && a.terminal == Some(false))
    );
}

#[tokio::test]
async fn a_reply_that_breaks_off_is_kept_until_a_retry_asks_for_it_again() {
    let f = Fixture::new(vec![
        broken_off("The disk is 4"),
        answer("The disk is 40% full."),
    ])
    .await;
    let (started, sink) = f.send(None, "check the disk").await;
    let conv = started.conversation.id;
    assert_eq!(sink.ended().await, AiTurnEndReason::Error);
    f.idle(&conv).await;
    assert_eq!(
        kinds(&sink.events()),
        [
            "opened",
            "request_started",
            "text",
            "entry",
            "error",
            "turn_ended"
        ]
    );
    assert!(matches!(
        &sink.events()[4],
        AiTurnEvent::Error {
            status: None,
            cause: AiErrorCause::Network,
            ..
        }
    ));
    let entries = f.entries(&conv);
    assert_eq!(entries.len(), 2);
    assert!(
        matches!(&entries[1].body, EntryBody::Assistant(a) if a.text == "The disk is 4" && a.interrupted)
    );
    assert!(
        matches!(
            sink.entries().as_slice(),
            [AiEntryView::Assistant {
                finish: AiFinish::Length,
                ..
            }]
        ),
        "the panel tells it from a stop"
    );
    let (entry_id, _) = f.stored(&conv).remove(1);

    let sink = f.retry(&conv, f.context()).unwrap();
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;
    let events = sink.events();
    assert_eq!(
        kinds(&events)[..3],
        ["request_started", "removed", "text"],
        "the part shows until the new reply does"
    );
    assert_eq!(events[1], AiTurnEvent::Removed { entry_id });
    let entries = f.entries(&conv);
    assert_eq!(entries.len(), 2);
    assert!(
        matches!(&entries[1].body, EntryBody::Assistant(a) if a.text == "The disk is 40% full.")
    );
    let requests = f.requests().await;
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0], requests[1]);
}

#[tokio::test]
async fn a_retry_that_gets_nothing_keeps_the_part_that_was_there() {
    let f = Fixture::new(vec![
        broken_off("The disk is 4"),
        overloaded(),
        answer("Side."),
        broken_off("It is 40"),
        answer("It is 40% full."),
    ])
    .await;
    let (started, sink) = f.send(None, "check the disk").await;
    let conv = started.conversation.id;
    assert_eq!(sink.ended().await, AiTurnEndReason::Error);
    f.idle(&conv).await;
    let kept = f.stored(&conv);
    assert_eq!(kept.len(), 2);

    let mut unlisted = f.context();
    unlisted.model_id = "gone".into();
    let sink = f.retry(&conv, unlisted).unwrap();
    assert_eq!(sink.ended().await, AiTurnEndReason::Error);
    f.idle(&conv).await;
    assert!(!kinds(&sink.events()).contains(&"removed"));
    assert_eq!(f.stored(&conv), kept);

    let sink = f.retry(&conv, f.context()).unwrap();
    sink.retrying().await;
    change_elsewhere(&f);
    let (answered, _) = f.side(&conv, "why?", None).await;
    assert_eq!(answered.unwrap().text, "Side.");
    f.manager.stop(&f.vault, f.env.as_ref(), &conv).await;
    assert_eq!(sink.ended().await, AiTurnEndReason::Stopped);
    assert_eq!(
        kinds(&sink.events()),
        ["request_started", "retrying", "turn_ended"]
    );
    assert_eq!(f.stored(&conv), kept);
    // Neither request carried it.
    let requests = f.requests().await;
    assert_eq!(requests[1], requests[0]);
    assert_eq!(
        messages(&requests[2]).len(),
        messages(&requests[0]).len() + 1
    );

    // A new reply that breaks off too takes its place all the same.
    let sink = f.retry(&conv, f.context()).unwrap();
    assert_eq!(sink.ended().await, AiTurnEndReason::Error);
    f.idle(&conv).await;
    assert_eq!(
        kinds(&sink.events()),
        [
            "request_started",
            "removed",
            "text",
            "entry",
            "error",
            "turn_ended"
        ]
    );
    let replies = |f: &Fixture| -> Vec<String> {
        let entries = f.entries(&conv).into_iter();
        let replies = entries.filter_map(|e| match e.body {
            EntryBody::Assistant(a) => Some(a.text),
            _ => None,
        });
        replies.collect()
    };
    assert_eq!(replies(&f), ["It is 40"]);
    let sink = f.retry(&conv, f.context()).unwrap();
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    assert_eq!(replies(&f), ["It is 40% full."]);
}

#[tokio::test]
async fn a_retry_that_brings_no_answer_keeps_the_part_that_was_there() {
    for (finish, reason) in [
        ("stop", AiTurnEndReason::Empty),
        ("length", AiTurnEndReason::Length),
        ("content_filter", AiTurnEndReason::Refused),
    ] {
        let f = Fixture::new(vec![
            sse(&[
                json!({"choices": [{"index": 0, "delta": {"reasoning_content": "Hm"}}]}),
                json!({"choices": [{"index": 0, "delta": {}, "finish_reason": finish}]}),
                json!({"choices": [], "usage": {"prompt_tokens": 100, "completion_tokens": 5}}),
            ]),
            answer("The disk is 40% full."),
        ])
        .await;
        let conv = cut_off_conversation(&f);
        let kept = f.stored(&conv);
        let sink = f.retry(&conv, f.context()).unwrap();
        assert_eq!(sink.ended().await, reason);
        f.idle(&conv).await;
        assert_eq!(
            kinds(&sink.events()),
            ["request_started", "reasoning", "usage", "turn_ended"]
        );
        assert_eq!(f.stored(&conv), kept);

        let sink = f.retry(&conv, f.context()).unwrap();
        assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
        let entries = f.entries(&conv);
        assert_eq!(entries.len(), 2);
        assert!(
            matches!(&entries[1].body, EntryBody::Assistant(a) if a.text == "The disk is 40% full.")
        );
    }
}

#[tokio::test]
async fn a_change_before_the_first_request_of_a_retry_does_not_bring_the_part_back() {
    let f = Fixture::new(vec![answer("The disk is 40% full.")]).await;
    let conv = cut_off_conversation(&f);
    let sink = f.retry(&conv, f.context()).unwrap();
    // The turn's task has not run yet.
    change_elsewhere(&f);
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    let requests = f.requests().await;
    assert_eq!(requests.len(), 1);
    assert!(!requests[0].to_string().contains("The disk is 4"));
}

#[tokio::test]
async fn the_panel_gets_the_part_back_when_another_device_went_on_after_it() {
    let (base_url, _) = stalling_server(&[text_delta("It is 40")]).await;
    let f = Fixture::with_base_url(None, base_url);
    let conv = cut_off_conversation(&f);
    let sink = f.retry(&conv, f.context()).unwrap();
    streamed(&sink, "It is 40").await;
    append(&mut lock(&f.vault), &conv, &AiEntry::user(3, "in percent")).unwrap();
    f.manager.stop(&f.vault, f.env.as_ref(), &conv).await;
    assert_eq!(sink.ended().await, AiTurnEndReason::Stopped);
    assert_eq!(
        kinds(&sink.events()),
        [
            "request_started",
            "removed",
            "text",
            "entry",
            "entry",
            "entry",
            "turn_ended"
        ]
    );
    assert_eq!(sink.entries()[..], f.detail(&conv).entries[1..]);
}

#[tokio::test]
async fn a_message_sent_during_a_retry_finds_only_the_newer_part() {
    let (base_url, bodies) = stalling_server(&[text_delta("It is 40")]).await;
    let f = Fixture::with_base_url(None, base_url);
    let conv = cut_off_conversation(&f);
    let sink = f.retry(&conv, f.context()).unwrap();
    streamed(&sink, "It is 40").await;
    let (_, sink) = f.send(Some(&conv), "in percent").await;
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    let texts: Vec<String> = messages(&bodies.lock().unwrap()[1])
        .iter()
        .map(|m| m["content"].to_string())
        .collect();
    assert!(
        !texts.iter().any(|t| t.contains("The disk is 4")),
        "{texts:?}"
    );
    assert!(texts.iter().any(|t| t.contains("It is 40")), "{texts:?}");
    assert_eq!(f.entries(&conv).len(), 4);
}

#[tokio::test]
async fn a_retry_of_a_part_lists_the_skills_that_changed_since() {
    let f = Fixture::new(vec![answer("Whole.")]).await;
    let conv = cut_off_conversation(&f);
    f.add_skill("nginx", "Debug nginx", &[]);
    let sink = f.retry(&conv, f.context()).unwrap();
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    let sent = user_messages(&f.requests().await[0]);
    let lists = hatoba_ai::tools::skills_block([("nginx", "Debug nginx")]);
    assert_eq!(*sent.last().unwrap(), lists);
    assert_eq!(sent.len(), 2);
    assert_eq!(
        f.requests().await[0]["messages"].as_array().unwrap().len(),
        3
    );
}

#[tokio::test]
async fn a_compact_after_a_part_starts_its_summary_with_the_lists() {
    let f = Fixture::new(vec![answer("SUMMARY.")]).await;
    let conv = cut_off_conversation(&f);
    f.add_skill("nginx", "Debug nginx", &[]);
    f.manager
        .compact(&f.vault, f.env.as_ref(), &conv, &f.context(), None, &|_| {})
        .await
        .unwrap();
    let lists = hatoba_ai::tools::skills_block([("nginx", "Debug nginx")]);
    let entries = f.entries(&conv);
    let EntryBody::Summary { text } = &entries.last().unwrap().body else {
        panic!("{entries:?}");
    };
    assert!(
        without_environment(text).ends_with(&format!("{lists}SUMMARY.")),
        "{text}"
    );
}

#[tokio::test]
async fn a_compaction_before_a_retry_keeps_the_part_that_was_there() {
    let f = Fixture::new(vec![
        broken_off("The disk is 4"),
        answer("SUMMARY"),
        ResponseTemplate::new(400),
        answer("Done."),
    ])
    .await;
    let (started, sink) = f.send(None, &"disk ".repeat(740)).await;
    let conv = started.conversation.id;
    assert_eq!(sink.ended().await, AiTurnEndReason::Error);
    f.idle(&conv).await;
    f.set_context_window(1_000);
    let sink = f.retry(&conv, f.context()).unwrap();
    assert_eq!(sink.ended().await, AiTurnEndReason::Error);
    f.idle(&conv).await;
    assert!(!kinds(&sink.events()).contains(&"removed"));

    let sink = f.retry(&conv, f.context()).unwrap();
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    let entries = f.entries(&conv);
    assert_eq!(entries.len(), 4);
    assert!(matches!(&entries[1].body, EntryBody::Assistant(a) if a.text == "The disk is 4"));
    assert!(matches!(&entries[2].body, EntryBody::Summary { .. }));
    assert!(matches!(&entries[3].body, EntryBody::Assistant(a) if a.text == "Done."));
    for request in &f.requests().await[1..] {
        assert!(!request.to_string().contains("The disk is 4"));
    }
}

#[tokio::test]
async fn a_wait_for_a_connection_ends_with_a_corrected_base_url() {
    let f = Fixture::new(vec![answer("Hello.")]).await;
    let mut right = String::new();
    f.set_provider(|p| {
        // Nothing listens there.
        right = std::mem::replace(&mut p.base_url, "http://127.0.0.1:1/v1".into());
    });
    let (_, sink) = f.send(None, "hi").await;
    let waits = |events: &[AiTurnEvent]| events.iter().any(|e| kind(e) == "retrying");
    sink.until("retrying", waits).await;
    let Some(AiTurnEvent::Retrying { retry }) = sink.events().pop() else {
        panic!("{:?}", sink.events());
    };
    assert_eq!(retry.attempt, None);
    assert!(
        retry
            .message
            .starts_with("could not connect to the server: "),
        "{retry:?}"
    );
    f.set_provider(|p| p.base_url = right);
    skip(Duration::from_secs(2)).await;
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
}

#[tokio::test]
async fn a_wait_ends_once_the_provider_can_no_longer_take_the_request() {
    type Change = fn(&Fixture);
    let changes: [(Change, &str); 3] = [
        (
            |f| lock(&f.vault).delete(&f.provider_id).unwrap(),
            "The model's provider no longer exists. Choose another model.",
        ),
        (
            |f| f.set_provider(|p| p.models[0].id = "m2".into()),
            "The model \"m1\" is not in its provider's model list. Choose another model.",
        ),
        (
            |f| f.set_provider(|p| p.protocol = AiProtocol::Anthropic),
            "The provider's protocol was changed before the request went through. Try again.",
        ),
    ];
    for (change, message) in changes {
        let f = Fixture::new(vec![overloaded(), answer("Too late.")]).await;
        let (started, sink) = f.send(None, "hi").await;
        sink.retrying().await;
        change(&f);
        skip(Duration::from_secs(120)).await;
        assert_eq!(sink.ended().await, AiTurnEndReason::Error);
        assert_eq!(sink.errors(), [(None, message.to_owned())]);
        assert_eq!(f.entries(&started.conversation.id).len(), 1);
        assert_eq!(f.requests().await.len(), 1);
    }
}

#[tokio::test]
async fn a_reply_that_breaks_off_while_the_model_reasons_is_asked_for_again() {
    let reasoning = json!({"choices": [{"index": 0, "delta": {"reasoning_content": "Hm"}}]});
    let f = Fixture::new(vec![
        raw_sse(format!("data: {reasoning}\n\n")),
        answer("Hello."),
    ])
    .await;
    let (started, sink) = f.send(None, "hi").await;
    let conv = started.conversation.id;
    sink.until("retrying", |e| {
        e.iter().any(|e| matches!(e, AiTurnEvent::Retrying { .. }))
    })
    .await;
    skip(Duration::from_secs(2)).await;
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;
    assert_eq!(
        kinds(&sink.events()),
        [
            "opened",
            "request_started",
            "reasoning",
            "retrying",
            "text",
            "usage",
            "entry",
            "done",
            "turn_ended"
        ]
    );
    let entries = f.entries(&conv);
    assert_eq!(entries.len(), 2);
    assert!(matches!(&entries[1].body, EntryBody::Assistant(a) if a.text == "Hello."));
    assert_eq!(f.requests().await.len(), 2);
}

#[tokio::test]
async fn a_whole_call_of_a_reply_that_breaks_off_does_not_run() {
    let f = Fixture::new(Vec::new()).await;
    f.set_provider(|p| p.protocol = AiProtocol::Anthropic);
    let block = json!({"type": "content_block_start", "index": 0, "content_block":
        {"type": "tool_use", "id": "toolu_1", "name": "run_command", "input": {}}});
    let input = json!({"type": "content_block_delta", "index": 0, "delta":
        {"type": "input_json_delta", "partial_json": "{\"command\":\"reboot\"}"}});
    Mock::given(path("/v1/v1/messages"))
        .respond_with(sse_events(&[
            ("content_block_start", block),
            ("content_block_delta", input),
            ("content_block_stop", json!({"type": "content_block_stop", "index": 0})),
            ("error", json!({"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}})),
        ]))
        .mount(f.server.as_ref().unwrap())
        .await;
    let (started, sink) = f.send(None, "hi").await;
    let conv = started.conversation.id;
    assert_eq!(sink.ended().await, AiTurnEndReason::Error);
    f.idle(&conv).await;
    // Without a `done`, the panel starts no call.
    assert_eq!(
        kinds(&sink.events()),
        [
            "opened",
            "request_started",
            "tool_call",
            "entry",
            "entry",
            "error",
            "turn_ended"
        ]
    );
    assert_eq!(sink.errors(), [(Some(529), "Overloaded".to_owned())]);
    let entries = f.entries(&conv);
    assert!(
        matches!(&entries[1].body, EntryBody::Assistant(a) if a.interrupted && a.finish == Finish::Length)
    );
    assert!(matches!(
        &entries[2].body,
        EntryBody::Tool { tool_call_id, status: ToolStatus::Cancelled, .. } if tool_call_id == "toolu_1"
    ));
    let late = f
        .result(&conv, "toolu_1", AiToolStatus::Ok, "rebooted", None)
        .await;
    assert!(late.is_err());
}

/// `request`, which goes through `waits` before it ends.
async fn through<T>(request: impl Future<Output = T>, waits: impl Future<Output = ()>) -> T {
    tokio::pin!(request);
    tokio::select! {
        biased;
        _ = &mut request => panic!("the request ended without its waits"),
        () = waits => {}
    }
    request.await
}

#[tokio::test]
async fn a_compact_request_is_sent_again() {
    // A summary shows only once it is whole, so one that breaks off is asked for again too.
    let f = Fixture::new(vec![
        answer("One."),
        overloaded(),
        broken_off("SUM").insert_header("retry-after", "0"),
        answer("SUMMARY"),
    ])
    .await;
    let (conv, _) = f.exchange(None, "one", f.context()).await;
    let (tx, mut retries) = mpsc::unbounded_channel();
    let on_retry = move |retry: AiRetry| tx.send(retry).unwrap();
    let context = f.context();
    let compact = f
        .manager
        .compact(&f.vault, f.env.as_ref(), &conv, &context, None, &on_retry);
    let waits = async {
        assert_eq!(retries.recv().await, Some(overloaded_wait()));
        skip(Duration::from_secs(120)).await;
        let second = retries.recv().await.unwrap();
        assert_eq!(
            (second.cause, second.attempt),
            (AiErrorCause::Network, Some(3))
        );
        skip(Duration::from_secs(2)).await;
    };
    let summary = through(compact, waits).await;
    assert!(
        matches!(summary.unwrap(), AiEntryView::Summary { text, .. } if text.ends_with("SUMMARY"))
    );
    assert_eq!(f.requests().await.len(), 4);
}

#[tokio::test]
async fn a_stop_ends_the_wait_of_a_compaction() {
    let f = Fixture::new(vec![answer("One."), overloaded()]).await;
    let (conv, _) = f.exchange(None, "one", f.context()).await;
    let (tx, mut retries) = mpsc::unbounded_channel();
    let on_retry = move |retry: AiRetry| tx.send(retry).unwrap();
    let context = f.context();
    let compact = f
        .manager
        .compact(&f.vault, f.env.as_ref(), &conv, &context, None, &on_retry);
    let stop = async {
        retries.recv().await.unwrap();
        // A page that was loaded again shows it, with a way to stop it.
        assert!(f.detail(&conv).running);
        f.manager.stop(&f.vault, f.env.as_ref(), &conv).await;
        assert!(!f.detail(&conv).running);
    };
    let stopped = through(compact, stop).await;
    assert_eq!(stopped.unwrap_err().code, ErrorCode::Cancelled);
    assert_eq!(f.entries(&conv).len(), 2);
}

#[tokio::test]
async fn a_side_question_is_sent_again() {
    let f = Fixture::new(vec![answer("One."), overloaded(), answer("Side.")]).await;
    let (conv, _) = f.exchange(None, "one", f.context()).await;
    let (tx, mut retries) = mpsc::unbounded_channel();
    let on_event = move |event: AiSideEvent| {
        if let AiSideEvent::Retrying { retry } = event {
            tx.send(retry).unwrap();
        }
    };
    let input = side_input(&f, &conv, 1, "why?", None);
    let question = f
        .manager
        .side_question(&f.vault, f.env.as_ref(), input, &on_event);
    let wait = async {
        assert_eq!(retries.recv().await, Some(overloaded_wait()));
        skip(Duration::from_secs(120)).await;
    };
    let answer = through(question, wait).await.unwrap();
    assert_eq!(answer.text, "Side.");
}

#[tokio::test]
async fn a_failed_side_question_says_why_and_a_suggestion_is_not_sent_again() {
    let quota = ResponseTemplate::new(429)
        .set_body_json(json!({"error": {"message": "No", "code": "insufficient_quota"}}));
    let f = Fixture::new(vec![answer("One."), quota, overloaded()]).await;
    let (conv, _) = f.exchange(None, "one", f.context()).await;
    let (failed, events) = f.side(&conv, "why?", None).await;
    let failed = failed.unwrap_err();
    assert_eq!(failed.ai_cause, Some(AiErrorCause::Quota));
    assert!(events.is_empty());
    let (reply, _) = f.stored(&conv).remove(1);
    let suggested = f
        .manager
        .suggest_message(&f.vault, f.env.as_ref(), &conv, &reply, &f.context())
        .await;
    assert_eq!(suggested.unwrap_err().http_status, Some(529));
    assert_eq!(f.requests().await.len(), 3);
}

#[tokio::test]
async fn an_automatic_compaction_shows_its_waits_in_the_turn() {
    let f = Fixture::new(vec![
        refused(),
        overloaded(),
        answer("SUMMARY"),
        answer("Done."),
    ])
    .await;
    let (conv, _) = f.exchange(None, &"disk ".repeat(740), f.context()).await;
    f.set_context_window(1_000);
    let sink = f.retry(&conv, f.context()).unwrap();
    sink.retrying().await;
    skip(Duration::from_secs(120)).await;
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    assert_eq!(f.requests().await.len(), 4);
}
