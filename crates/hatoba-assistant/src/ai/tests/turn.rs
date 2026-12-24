use super::*;

#[tokio::test]
async fn a_provider_error_ends_the_turn_and_retry_goes_on() {
    let f = Fixture::new(vec![
        ResponseTemplate::new(503)
            .set_body_json(json!({"error": {"message": "overloaded, try later"}})),
        answer("Recovered."),
    ])
    .await;
    let (started, sink) = f.send(None, "hi").await;
    let conv = started.conversation.id;
    assert_eq!(sink.ended().await, AiTurnEndReason::Error);
    assert_eq!(
        sink.errors(),
        [(Some(503), "overloaded, try later".to_owned())]
    );
    f.idle(&conv).await;
    assert_eq!(f.entries(&conv).len(), 1);

    let retry = f.retry(&conv, f.context()).unwrap();
    assert_eq!(retry.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;
    let entries = f.entries(&conv);
    assert_eq!(entries.len(), 2);
    assert!(matches!(&entries[1].body, EntryBody::Assistant(a) if a.text == "Recovered."));

    let refused = f.retry(&conv, f.context()).unwrap_err();
    assert_eq!(refused.code, ErrorCode::InvalidInput);
    assert_eq!(f.requests().await.len(), 2);
}

#[tokio::test]
async fn a_reply_without_an_answer_ends_the_turn_as_empty_and_retry_leaves_it_out() {
    let finish =
        |reason: &str| json!({"choices": [{"index": 0, "delta": {}, "finish_reason": reason}]});
    let f = Fixture::new(vec![
        sse(&[
            json!({"choices": [{"index": 0, "delta": {"role": "assistant", "reasoning_content": "Thinking it over."}}]}),
            finish("stop"),
        ]),
        sse(&[text_delta(" \n "), finish("stop")]),
        sse(&[
            json!({"choices": [{"index": 0, "delta": {"reasoning_content": "Still thinking."}}]}),
            finish("length"),
        ]),
        answer("Recovered."),
    ])
    .await;
    let (started, sink) = f.send(None, "hi").await;
    let conv = started.conversation.id;
    assert_eq!(sink.ended().await, AiTurnEndReason::Empty);
    assert!(sink.errors().is_empty());
    f.idle(&conv).await;
    let entries = f.entries(&conv);
    assert_eq!(entries.len(), 2);
    assert!(matches!(&entries[1].body, EntryBody::Assistant(a)
        if a.text.is_empty() && a.reasoning.as_deref() == Some("Thinking it over.")));

    let retry = f.retry(&conv, f.context()).unwrap();
    assert_eq!(retry.ended().await, AiTurnEndReason::Empty);
    f.idle(&conv).await;
    let retry = f.retry(&conv, f.context()).unwrap();
    assert_eq!(retry.ended().await, AiTurnEndReason::Length);
    f.idle(&conv).await;
    let retry = f.retry(&conv, f.context()).unwrap();
    assert_eq!(retry.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;
    let entries = f.entries(&conv);
    assert_eq!(entries.len(), 5);
    assert!(matches!(&entries[4].body, EntryBody::Assistant(a) if a.text == "Recovered."));

    let requests = f.requests().await;
    assert_eq!(requests.len(), 4);
    for body in &requests {
        let roles: Vec<&str> = messages(body)
            .iter()
            .map(|m| m["role"].as_str().unwrap())
            .collect();
        assert_eq!(roles, ["system", "user", "user"]);
    }
}

fn stored_effort(f: &Fixture, conversation_id: &str) -> Option<CoreEffort> {
    lock(&f.vault)
        .get(conversation_id)
        .and_then(Item::as_ai_conversation)
        .unwrap()
        .effort
}

#[tokio::test]
async fn the_thinking_level_goes_with_every_request_and_stays_with_the_conversation() {
    let f = Fixture::new(vec![
        calls(&[("call_1", "web_search", json!({"query": "x"}))]),
        answer("Done."),
        ResponseTemplate::new(400).set_body_json(json!({"error": {
            "message": "Unsupported parameter: 'reasoning_effort' is not supported with this model."
        }})),
        answer("Without the level."),
        answer("At Default."),
    ])
    .await;
    let at = |effort| AiTurnContext {
        effort,
        ..f.context()
    };

    // A new conversation stores the level, and each request of the turn carries it. The model
    // offers Low to High (nothing is known about it), so Max is sent as High.
    let (started, sink) = f.send_with(None, "hi", at(Some(AiEffort::Max))).await;
    let conv = started.conversation.id;
    assert_eq!(started.conversation.effort, Some(AiEffort::Max));
    assert_eq!(stored_effort(&f, &conv), Some(CoreEffort::Max));
    sink.done_with(AiFinish::ToolCalls).await;
    f.result(&conv, "call_1", AiToolStatus::Ok, "found", None)
        .await
        .unwrap();
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;

    let (_, sink) = f
        .send_with(Some(&conv), "again", at(Some(AiEffort::Low)))
        .await;
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;
    assert_eq!(
        kinds(&sink.events())
            .iter()
            .filter(|k| **k == "effort_ignored")
            .count(),
        1
    );
    assert_eq!(stored_effort(&f, &conv), Some(CoreEffort::Low));

    let (started, sink) = f.send_with(Some(&conv), "plain", at(None)).await;
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;
    assert_eq!(started.conversation.effort, None);
    assert_eq!(stored_effort(&f, &conv), None);
    assert!(!kinds(&sink.events()).contains(&"effort_ignored"));

    let requests = f.requests().await;
    let efforts: Vec<Option<&str>> = requests
        .iter()
        .map(|body| body.get("reasoning_effort").and_then(Value::as_str))
        .collect();
    assert_eq!(
        efforts,
        [Some("high"), Some("high"), Some("low"), None, None]
    );

    let retry = f.retry(&conv, at(Some(AiEffort::Medium))).unwrap_err();
    assert_eq!(retry.code, ErrorCode::InvalidInput, "nothing to retry");
    assert_eq!(stored_effort(&f, &conv), None);
}

#[tokio::test]
async fn a_retry_keeps_the_level_it_was_sent_with() {
    let f = Fixture::new(vec![
        ResponseTemplate::new(503).set_body_json(json!({"error": {"message": "busy"}})),
        answer("Recovered."),
    ])
    .await;
    let (started, sink) = f.send(None, "hi").await;
    let conv = started.conversation.id;
    assert_eq!(sink.ended().await, AiTurnEndReason::Error);
    f.idle(&conv).await;
    assert_eq!(stored_effort(&f, &conv), None);

    let context = AiTurnContext {
        effort: Some(AiEffort::Medium),
        ..f.context()
    };
    let retry = f.retry(&conv, context).unwrap();
    assert_eq!(retry.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;
    assert_eq!(stored_effort(&f, &conv), Some(CoreEffort::Medium));
    assert_eq!(f.requests().await[1]["reasoning_effort"], "medium");
    assert_eq!(f.detail(&conv).conversation.effort, Some(AiEffort::Medium));
}

#[tokio::test]
async fn an_unknown_model_is_an_error_of_the_turn() {
    let f = Fixture::new(Vec::new()).await;
    let sink = Arc::new(Sink::default());
    let (started, task) = f
        .manager
        .send(
            &f.vault,
            f.env(),
            AiSendInput {
                conversation_id: None,
                text: "hi".into(),
                context: AiTurnContext {
                    model_id: "gone".into(),
                    ..f.context()
                },
            },
            sink.clone(),
        )
        .await
        .unwrap();
    tokio::spawn(task);
    assert_eq!(sink.ended().await, AiTurnEndReason::Error);
    assert_eq!(sink.errors().len(), 1);
    assert!(sink.errors()[0].1.contains("gone"));
    assert_eq!(f.entries(&started.conversation.id).len(), 1);
    assert!(f.requests().await.is_empty());

    let empty = f
        .manager
        .send(
            &f.vault,
            f.env(),
            AiSendInput {
                conversation_id: None,
                text: " \n ".into(),
                context: f.context(),
            },
            sink,
        )
        .await;
    assert_eq!(empty.err().unwrap().field.as_deref(), Some("text"));
}

#[tokio::test]
async fn consecutive_all_duplicate_tool_call_id_responses_stop_at_three() {
    let dup = || {
        calls(&[
            ("dup_0", "read_terminal", json!({})),
            ("dup_0", "read_terminal", json!({})),
        ])
    };
    let f = Fixture::new(vec![dup(), dup(), dup(), dup()]).await;
    let (started, sink) = f.send(None, "loop").await;
    assert_eq!(sink.ended().await, AiTurnEndReason::Error);
    assert_eq!(sink.errors().len(), 1);
    f.idle(&started.conversation.id).await;
    assert_eq!(f.requests().await.len(), 3);
}

#[tokio::test]
async fn deleting_a_conversation_forgets_its_mcp_offer() {
    let f = Fixture::new(vec![answer("hi")]).await;
    let (started, sink) = f.send(None, "hello").await;
    let conv = started.conversation.id;
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;

    f.manager.0.mcp.record_offer(&conv, Arc::default());
    assert!(f.manager.0.mcp.has_offer(&conv));

    f.manager
        .delete_conversation(&f.vault, f.env().as_ref(), &conv)
        .unwrap();
    assert!(!f.manager.0.mcp.has_offer(&conv));
}

#[tokio::test]
async fn anthropic_raw_replay_refusal_is_remembered_per_conversation_only() {
    let sse_reply = |text: &str| {
        ResponseTemplate::new(200)
            .insert_header("content-type", "text/event-stream")
            .set_body_string(format!(
                "event: message_start\ndata: {{\"type\":\"message_start\",\"message\":{{\"id\":\"m1\",\"usage\":{{\"input_tokens\":10,\"output_tokens\":0}}}}}}\n\n\
                 event: content_block_start\ndata: {{\"type\":\"content_block_start\",\"index\":0,\"content_block\":{{\"type\":\"text\",\"text\":\"\"}}}}\n\n\
                 event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"{text}\"}}}}\n\n\
                 event: content_block_stop\ndata: {{\"type\":\"content_block_stop\",\"index\":0}}\n\n\
                 event: message_delta\ndata: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"end_turn\"}},\"usage\":{{\"output_tokens\":5}}}}\n\n\
                 event: message_stop\ndata: {{\"type\":\"message_stop\"}}\n\n"
            ))
    };
    let sse_tool_call = ResponseTemplate::new(200)
        .insert_header("content-type", "text/event-stream")
        .set_body_string(
            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m2\",\"usage\":{\"input_tokens\":10,\"output_tokens\":0}}}\n\n\
             event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n\
             event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"new thought\"}}\n\n\
             event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"sig-new\"}}\n\n\
             event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n\
             event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"read_terminal\",\"input\":{}}}\n\n\
             event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":1}\n\n\
             event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":5}}\n\n\
             event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
        );
    let server = MockServer::start().await;
    // Conv A first attempt fails with an invalid thinking signature; retry returns a newly signed
    // thinking + tool_use reply so we also verify the tool continuation replays `sig-new`.
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "error": {"message": "Invalid signature in thinking block"}
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(sse_tool_call)
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(sse_reply("ok"))
        .mount(&server)
        .await;

    let f = Fixture::new(vec![]).await;
    let provider_id = {
        let mut v = lock(&f.vault);
        v.put(
            None,
            Item::AiProvider(AiProvider {
                name: "Anthropic".into(),
                protocol: AiProtocol::Anthropic,
                base_url: server.uri(),
                api_key: Zeroizing::new("sk-ant".into()),
                models: vec![AiModel {
                    id: "claude-sonnet-4-5".into(),
                    name: "Claude".into(),
                    ..AiModel::default()
                }],
                ..AiProvider::default()
            }),
        )
        .unwrap()
    };
    let ctx = AiTurnContext {
        provider_id: provider_id.clone(),
        model_id: "claude-sonnet-4-5".into(),
        ..f.context()
    };
    let seed_with_raw = |title: &str| {
        let mut v = lock(&f.vault);
        let id = v
            .put(
                None,
                Item::AiConversation(AiConversation {
                    title: title.into(),
                    ..AiConversation::default()
                }),
            )
            .unwrap();
        append(&mut v, &id, &AiEntry::user(1, manual("first"))).unwrap();
        append(
            &mut v,
            &id,
            &AiEntry::assistant(
                2,
                AssistantEntry {
                    provider_id: provider_id.clone(),
                    model_id: "claude-sonnet-4-5".into(),
                    text: "prior".into(),
                    raw: json!([
                        {"type": "thinking", "thinking": "hmm", "signature": "sig-old"},
                        {"type": "text", "text": "prior"}
                    ]),
                    finish: Finish::Stop,
                    ..AssistantEntry::default()
                },
            ),
        )
        .unwrap();
        id
    };
    let conv_a = seed_with_raw("A");
    let conv_b = seed_with_raw("B");

    // Turn 1 in conv A: sends sig-old -> 400 -> retries without raw -> returns sig-new + tool_use;
    // tool continuation skips sig-old while still replaying sig-new.
    let (_, sink) = f.send_with(Some(&conv_a), "second", ctx.clone()).await;
    sink.done_with(AiFinish::ToolCalls).await;
    f.result(&conv_a, "toolu_1", AiToolStatus::Ok, "screen", None)
        .await
        .unwrap();
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv_a).await;

    // Turn 2 in conv A: still skips sig-old while keeping sig-new (1 request).
    let (_, sink) = f.send_with(Some(&conv_a), "third", ctx.clone()).await;
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv_a).await;

    // Turn 1 in conv B: unaffected by conv A, so it still sends sig-old (1 request).
    let (_, sink) = f.send_with(Some(&conv_b), "other", ctx).await;
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv_b).await;

    let bodies: Vec<Value> = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect();
    assert_eq!(bodies.len(), 5);
    let has_sig = |body: &Value, sig: &str| {
        body.to_string()
            .contains(&format!("\"signature\":\"{sig}\""))
    };
    assert!(has_sig(&bodies[0], "sig-old"));
    assert!(!has_sig(&bodies[1], "sig-old"));
    assert!(!has_sig(&bodies[2], "sig-old"));
    assert!(has_sig(&bodies[2], "sig-new"));
    assert!(!has_sig(&bodies[3], "sig-old"));
    assert!(has_sig(&bodies[3], "sig-new"));
    assert!(has_sig(&bodies[4], "sig-old"));
}

#[test]
fn an_edit_lowers_the_raw_replay_bound_to_the_newest_kept_entry() {
    let manager = AiManager::default();
    let ids: Vec<String> = ["01", "02", "03", "04"].map(String::from).into();
    // Rejected through an entry the edit deletes, stored by a device whose clock ran ahead.
    manager.note_raw_ignored("c", Some("09"));
    assert_eq!(manager.raw_from("c", &ids), 4);
    // Entries after the newest one kept get ids above it, and replay their raw blocks again.
    manager.keep_no_raw_within("c", Some("02"));
    assert_eq!(manager.raw_from("c", &ids), 2);
    manager.keep_no_raw_within("c", Some("03"));
    assert_eq!(manager.raw_from("c", &ids), 2);
    manager.keep_no_raw_within("c", None);
    assert_eq!(manager.raw_from("c", &ids), 0);
}
