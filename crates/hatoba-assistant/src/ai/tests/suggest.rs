use super::*;

impl Fixture {
    async fn suggest(&self, conversation_id: &str) -> AppResult<Option<String>> {
        self.manager
            .suggest_message(
                &self.vault,
                self.env.as_ref(),
                conversation_id,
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
        tokio::spawn(async move {
            manager
                .suggest_message(&vault, env.as_ref(), &conversation_id, &context)
                .await
        })
    }
}

#[tokio::test]
async fn a_suggestion_is_the_next_request_with_the_instruction_and_stores_nothing() {
    let f = Fixture::new(vec![
        answer("Uptime is 3 days."),
        answer("“and the load?”"),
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
fn a_suggestion_is_one_line_without_the_quotes_around_it() {
    assert_eq!(
        suggestion("  restart nginx \n").as_deref(),
        Some("restart nginx")
    );
    assert_eq!(
        suggestion("\"restart nginx\"").as_deref(),
        Some("restart nginx")
    );
    assert_eq!(suggestion("「那就重启吧」").as_deref(), Some("那就重启吧"));
    assert_eq!(
        suggestion("\"a\" or \"b\"?").as_deref(),
        Some("\"a\" or \"b\"?")
    );
    assert_eq!(suggestion(""), None);
    assert_eq!(suggestion("\"\""), None);
    assert_eq!(suggestion("Sure.\nRestart it."), None);
    assert_eq!(suggestion(&"a".repeat(201)), None);
}
