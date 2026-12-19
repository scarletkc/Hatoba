use super::*;

impl Fixture {
    fn last_entry_id(&self, conversation_id: &str) -> String {
        entry_id(self.detail(conversation_id).entries.last().unwrap()).to_owned()
    }

    async fn suggest(&self, conversation_id: &str) -> AppResult<Option<String>> {
        let reply = self.last_entry_id(conversation_id);
        self.suggest_after(conversation_id, &reply).await
    }

    async fn suggest_after(
        &self,
        conversation_id: &str,
        reply_id: &str,
    ) -> AppResult<Option<String>> {
        self.manager
            .suggest_message(
                &self.vault,
                self.env.as_ref(),
                conversation_id,
                reply_id,
                &self.context(),
            )
            .await
    }

    fn spawn_suggest(
        &self,
        conversation_id: &str,
    ) -> tokio::task::JoinHandle<AppResult<Option<String>>> {
        let (manager, vault, env) = (self.manager.clone(), self.vault.clone(), self.env.clone());
        let (conversation_id, context) = (conversation_id.to_owned(), self.context());
        let reply = self.last_entry_id(&conversation_id);
        tokio::spawn(async move {
            manager
                .suggest_message(&vault, env.as_ref(), &conversation_id, &reply, &context)
                .await
        })
    }
}

#[tokio::test]
async fn a_suggestion_is_the_next_request_with_the_instruction_and_stores_nothing() {
    let f = Fixture::new(vec![
        answer("Uptime is 3 days."),
        answer("<suggestion>“and the load?”</suggestion>"),
        calls(&[("x1", "run_command", json!({"command": "uptime"}))]),
    ])
    .await;
    let (conv, _) = f.exchange(None, "uptime?", f.context()).await;
    let stored = f.entries(&conv);
    let changes = f.env.changes.load(Ordering::SeqCst);

    assert_eq!(
        f.suggest(&conv).await.unwrap().as_deref(),
        Some("and the load?")
    );
    assert_eq!(f.entries(&conv), stored);
    assert_eq!(f.env.changes.load(Ordering::SeqCst), changes);
    let requests = f.requests().await;
    let (turn, suggestion) = (&requests[0], &requests[1]);
    assert_eq!(tool_names(suggestion), tool_names(turn));
    assert_eq!(system_of(suggestion), system_of(turn));
    let (before, after) = messages(suggestion).split_at(messages(turn).len());
    assert_eq!(before, &messages(turn)[..]);
    assert_eq!(after.len(), 2);
    assert_eq!(after[0]["role"], "assistant");
    assert_eq!(
        after[1],
        json!({"role": "user", "content": SUGGEST_INSTRUCTION})
    );

    // None of its calls runs.
    assert_eq!(f.suggest(&conv).await.unwrap(), None);
    assert_eq!(f.entries(&conv), stored);
}

#[tokio::test]
async fn an_anthropic_suggestion_keeps_the_prefix_and_asks_for_less_output() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(Script(Mutex::new(
            vec![
                anthropic_answer("Uptime is 3 days."),
                anthropic_answer("<suggestion>and the load?</suggestion>"),
            ]
            .into(),
        )))
        .mount(&server)
        .await;
    let base_url = server.uri();
    let f = Fixture::with_base_url(Some(server), base_url);
    {
        let mut v = lock(&f.vault);
        let mut provider = v
            .get(&f.provider_id)
            .and_then(Item::as_ai_provider)
            .cloned()
            .unwrap();
        provider.protocol = AiProtocol::Anthropic;
        provider.models[0].context_window = Some(200_000);
        provider.models[0].max_output_tokens = Some(64_000);
        v.put(Some(&f.provider_id), Item::AiProvider(provider))
            .unwrap();
    }
    let (conv, _) = f.exchange(None, "uptime?", f.context()).await;
    assert_eq!(
        f.suggest(&conv).await.unwrap().as_deref(),
        Some("and the load?")
    );

    let requests = f.requests().await;
    let (turn, suggestion) = (&requests[0], &requests[1]);
    assert_eq!(turn["max_tokens"], 64_000);
    assert_eq!(suggestion["max_tokens"], 16_000);
    let rest = |body: &Value| {
        let mut body = without_messages(body);
        body.as_object_mut().unwrap().remove("max_tokens");
        body
    };
    assert_eq!(rest(suggestion), rest(turn));
    let (before, after) = messages(suggestion).split_at(messages(turn).len());
    assert_eq!(before, &messages(turn)[..]);
    assert_eq!(
        after[1],
        json!({"role": "user", "content": [{"type": "text", "text": SUGGEST_INSTRUCTION}]})
    );
}

#[tokio::test]
async fn no_suggestion_follows_a_reply_that_entries_came_after() {
    let f = Fixture::new(vec![answer("Uptime is 3 days."), answer("Load is 0.1.")]).await;
    let (conv, _) = f.exchange(None, "uptime?", f.context()).await;
    let seen = f.last_entry_id(&conv);
    // As a sync can bring them while the request is on its way.
    f.exchange(Some(&conv), "and the load?", f.context()).await;

    assert_eq!(f.suggest_after(&conv, &seen).await.unwrap(), None);
    assert_eq!(f.requests().await.len(), 2);
}

#[tokio::test]
async fn no_suggestion_goes_to_a_provider_saved_since_the_reply() {
    let f = Fixture::new(vec![answer("Uptime is 3 days.")]).await;
    let (conv, _) = f.exchange(None, "uptime?", f.context()).await;
    {
        let mut v = lock(&f.vault);
        let mut provider = v
            .get(&f.provider_id)
            .and_then(Item::as_ai_provider)
            .cloned()
            .unwrap();
        provider.base_url = "http://127.0.0.1:9/v1".into();
        v.put(Some(&f.provider_id), Item::AiProvider(provider))
            .unwrap();
    }

    assert_eq!(f.suggest(&conv).await.unwrap(), None);
    assert_eq!(f.requests().await.len(), 1);
}

#[tokio::test]
async fn no_suggestion_follows_a_reply_that_did_not_finish() {
    let f = Fixture::new(vec![answer("Uptime is 3 days.")]).await;
    let (conv, _) = f.exchange(None, "uptime?", f.context()).await;
    append(
        &mut lock(&f.vault),
        &conv,
        &AiEntry::assistant(
            0,
            AssistantEntry {
                provider_id: f.provider_id.clone(),
                model_id: "m1".into(),
                text: "Let me check".into(),
                interrupted: true,
                ..AssistantEntry::default()
            },
        ),
    )
    .unwrap();

    assert_eq!(f.suggest(&conv).await.unwrap(), None);
    assert_eq!(f.requests().await.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_suggestion_stops_for_a_newer_one_a_stop_and_the_lock() {
    let slow = || answer("slow").set_delay(Duration::from_secs(30));
    let f = Fixture::new(vec![answer("Done."), slow(), slow(), slow()]).await;
    let (conv, _) = f.exchange(None, "look", f.context()).await;
    let stopped = |result: AppResult<Option<String>>| {
        assert_eq!(result.unwrap_err().code, ErrorCode::Cancelled);
    };
    let within = Duration::from_secs(10);

    let first = f.spawn_suggest(&conv);
    f.wait_for_requests(2).await;
    // Quitting loses nothing the user asked for.
    assert!(f.manager.unfinished().is_empty());
    let second = f.spawn_suggest(&conv);
    stopped(tokio::time::timeout(within, first).await.unwrap().unwrap());
    f.wait_for_requests(3).await;
    f.manager.side_stop(&conv, 0);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!second.is_finished());
    f.manager.suggestion_stop(&conv);
    stopped(tokio::time::timeout(within, second).await.unwrap().unwrap());

    let third = f.spawn_suggest(&conv);
    f.wait_for_requests(4).await;
    f.manager.stop_all(&mut lock(&f.vault));
    stopped(tokio::time::timeout(within, third).await.unwrap().unwrap());
    assert!(f.manager.0.ops.lock().unwrap().is_empty());
}

#[test]
fn a_suggestion_is_one_line_between_the_tags_without_the_quotes_around_it() {
    let tagged = |text: &str| suggestion(&format!("<suggestion>{text}</suggestion>"));
    assert_eq!(
        tagged("  restart nginx \n").as_deref(),
        Some("restart nginx")
    );
    assert_eq!(
        tagged("\"restart nginx\"").as_deref(),
        Some("restart nginx")
    );
    assert_eq!(tagged("「那就重启吧」").as_deref(), Some("那就重启吧"));
    assert_eq!(
        tagged("\"a\" or \"b\"?").as_deref(),
        Some("\"a\" or \"b\"?")
    );
    assert_eq!(tagged(""), None);
    assert_eq!(tagged("\"\""), None);
    assert_eq!(tagged("Sure.\nRestart it."), None);
    for line_break in ["\r", "\u{85}", "\u{2028}", "\u{2029}"] {
        assert_eq!(tagged(&format!("Sure.{line_break}Restart it.")), None);
    }
    assert_eq!(tagged(&"a".repeat(201)), None);

    assert_eq!(
        suggestion("They would say: <suggestion>restart it</suggestion> probably.").as_deref(),
        Some("restart it")
    );
    // A note instead of a suggestion.
    assert_eq!(suggestion("(No suggestion)"), None);
    assert_eq!(suggestion("restart nginx"), None);
    assert_eq!(suggestion("<suggestion>restart nginx"), None);
}
