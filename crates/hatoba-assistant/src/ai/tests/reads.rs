use super::*;
use crate::ai::entries::{CachedEntries, Entries};
use hatoba_core::model::AiModelRef as CoreModelRef;

fn enable_context_window(f: &Fixture) {
    let mut v = lock(&f.vault);
    let mut provider = v
        .get(&f.provider_id)
        .and_then(Item::as_ai_provider)
        .cloned()
        .unwrap();
    provider.models[0].context_window = Some(128_000);
    v.put(Some(&f.provider_id), Item::AiProvider(provider))
        .unwrap();
}

fn seed_history(f: &Fixture, pairs: usize) -> (String, String, String) {
    let mut v = lock(&f.vault);
    let conv = v
        .put(
            None,
            Item::AiConversation(AiConversation {
                title: "Seeded".into(),
                ..AiConversation::default()
            }),
        )
        .unwrap();
    let mut first_user = String::new();
    let mut last_user = String::new();
    for i in 0..pairs {
        let id = append(
            &mut v,
            &conv,
            &AiEntry::user(i as i64 * 2, manual(&format!("q{i}"))),
        )
        .unwrap();
        if first_user.is_empty() {
            first_user.clone_from(&id);
        }
        last_user = id;
        let reply = AiEntry::assistant(
            i as i64 * 2 + 1,
            AssistantEntry {
                provider_id: f.provider_id.clone(),
                model_id: "m1".into(),
                text: format!("a{i}"),
                finish: Finish::Stop,
                ..AssistantEntry::default()
            },
        );
        append(&mut v, &conv, &reply).unwrap();
    }
    (conv, first_user, last_user)
}

fn parts_read(f: &Fixture) -> usize {
    lock(&f.vault).ai_parts_read()
}

/// Waits for `wait_for_results` to finish its initial check and park on `Notify`, so subsequent
/// counts do not race the turn loop.
async fn wait_for_parts(f: &Fixture, target: usize) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while parts_read(f) < target {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for parts read"
        );
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

#[tokio::test]
async fn turn_and_call_paths_load_conversation_entries_minimally() {
    // 1. Plain send on a 20-entry conversation (10 user + 10 assistant).
    // Before sharing loaded entries across the turn: 121 parts read (6 full loads).
    let f = Fixture::new(vec![answer("done")]).await;
    enable_context_window(&f);
    let (conv, _, _) = seed_history(&f, 10);
    let before = parts_read(&f);
    let (_, sink) = f.send(Some(&conv), "follow-up").await;
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    assert_eq!(parts_read(&f) - before, 20);

    // 2. Edit-resend of the last user message on a 20-entry conversation.
    // Before: 133 parts read (7 full loads).
    let f = Fixture::new(vec![answer("edited reply")]).await;
    enable_context_window(&f);
    let (conv, _, last_user) = seed_history(&f, 10);
    let before = parts_read(&f);
    let sink = Arc::new(Sink::default());
    let (_, task) = f
        .manager
        .edit_resend(
            &f.vault,
            f.env(),
            conv.clone(),
            &last_user,
            "edited follow-up".into(),
            f.context(),
            sink.clone(),
        )
        .await
        .unwrap();
    tokio::spawn(task);
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    assert_eq!(parts_read(&f) - before, 20);

    // 3. Tool round + tool_run + second round on a 20-entry conversation.
    // Before: 122 + 44 + 25 = 191 parts read.
    // After: 20 (initial) + 1 (wait #1) + 2 (tool_run) + 2 (wait #2) + 2 (round-2 sync) = 27.
    let f = Fixture::new(vec![
        calls(&[("c1", "read_skill", json!({"name": "demo"}))]),
        answer("final"),
    ])
    .await;
    enable_context_window(&f);
    f.add_skill("demo", "demo skill", &[("SKILL.md", "body")]);
    let (conv, _, _) = seed_history(&f, 10);
    let before = parts_read(&f);
    let (_, sink) = f.send(Some(&conv), "run a skill").await;
    sink.done_with(AiFinish::ToolCalls).await;
    wait_for_parts(&f, before + 21).await;
    assert_eq!(parts_read(&f) - before, 21);

    f.run(&conv, "c1", None, None).await.unwrap();
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    assert_eq!(parts_read(&f) - before, 27);

    // 4. Frontend tool_result turn on a 20-entry conversation.
    // Before: 122 + 22 + 25 = 169 parts read.
    // After: 20 (initial) + 1 (wait #1) + 1 (tool_result) + 2 (wait #2) + 2 (round-2 sync) = 26.
    let f = Fixture::new(vec![
        calls(&[("c1", "read_terminal", json!({}))]),
        answer("after"),
    ])
    .await;
    enable_context_window(&f);
    let (conv, _, _) = seed_history(&f, 10);
    let before = parts_read(&f);
    let (_, sink) = f.send(Some(&conv), "read screen").await;
    sink.done_with(AiFinish::ToolCalls).await;
    wait_for_parts(&f, before + 21).await;
    assert_eq!(parts_read(&f) - before, 21);

    f.result(&conv, "c1", AiToolStatus::Ok, "screen", None)
        .await
        .unwrap();
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    assert_eq!(parts_read(&f) - before, 26);

    // 5. Judge call on an open tool call in a 22-entry conversation.
    // Before: 44 parts read (2 full loads). First load stays full for judge_state across
    // summaries; post-request check uses load_open (1 part).
    let judge_server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/systemone"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "model": "jev-1.13.0",
            "answers": {
                "requested": {"type": "noul", "noul": 0.99},
                "forbidden": {"type": "noul", "noul": 0.0},
                "changes_anything": {"type": "noul", "noul": 0.0},
                "destroys_data": {"type": "noul", "noul": 0.0},
                "touches_secrets": {"type": "noul", "noul": 0.0},
                "sends_data_out": {"type": "noul", "noul": 0.0},
                "security_change": {"type": "noul", "noul": 0.0},
                "runs_unseen_code": {"type": "noul", "noul": 0.0}
            },
            "usage": {"input_tokens": 1, "output_tokens": 1}
        })))
        .mount(&judge_server)
        .await;
    let f = Fixture::new(vec![calls(&[(
        "c1",
        "run_command",
        json!({"command": "uptime"}),
    )])])
    .await;
    enable_context_window(&f);
    {
        let mut v = lock(&f.vault);
        let pid = v
            .put(
                None,
                Item::AiProvider(AiProvider {
                    name: "Jev".into(),
                    protocol: AiProtocol::SystemOne,
                    base_url: format!("{}/v1", judge_server.uri()),
                    api_key: Zeroizing::new("sk-judge".into()),
                    models: vec![AiModel {
                        id: "jev-1.13.0".into(),
                        name: "Jev".into(),
                        ..AiModel::default()
                    }],
                    ..AiProvider::default()
                }),
            )
            .unwrap();
        let mut settings = v.settings();
        settings.ai.judge_model = Some(CoreModelRef {
            provider_id: pid,
            model_id: "jev-1.13.0".into(),
        });
        v.put(Some(SETTINGS_ID), Item::Settings(settings)).unwrap();
    }
    let (conv, _, _) = seed_history(&f, 10);
    let before_turn = parts_read(&f);
    let (_, sink) = f.send(Some(&conv), "uptime").await;
    sink.done_with(AiFinish::ToolCalls).await;
    wait_for_parts(&f, before_turn + 21).await;
    let before_judge = parts_read(&f);
    f.manager.judge(&f.vault, &conv, "c1", None).await.unwrap();
    assert_eq!(parts_read(&f) - before_judge, 23);
}

#[tokio::test]
async fn edit_resend_of_first_message_truncates_cache_cleanly() {
    let f = Fixture::new(vec![answer("fresh reply")]).await;
    enable_context_window(&f);
    let (conv, first_user, _) = seed_history(&f, 5);
    let before = parts_read(&f);
    let sink = Arc::new(Sink::default());
    let (_, task) = f
        .manager
        .edit_resend(
            &f.vault,
            f.env(),
            conv.clone(),
            &first_user,
            "brand new start".into(),
            f.context(),
            sink.clone(),
        )
        .await
        .unwrap();
    tokio::spawn(task);
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    assert_eq!(parts_read(&f) - before, 10);

    let sent = f.requests().await;
    assert_eq!(sent.len(), 1);
    let messages = sent[0]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert!(
        messages[1]["content"]
            .as_str()
            .unwrap()
            .contains("brand new start")
    );
}

#[tokio::test]
async fn cached_entries_sync_and_load_open_handle_appends_and_rewrites() {
    let f = Fixture::new(vec![]).await;
    let (conv, first_user, last_user) = seed_history(&f, 5);
    let mut v = lock(&f.vault);

    let mut cached = CachedEntries::load(&v, &conv).unwrap();
    assert_eq!(cached.entries.list.len(), 10);
    let last_assistant = cached.entries.newest_response().unwrap();

    // Unchanged vault reads zero parts.
    let before = v.ai_parts_read();
    cached.sync(&v, &conv).unwrap();
    assert_eq!(v.ai_parts_read() - before, 0);

    // Strictly newer append reads only the appended part.
    let extra_id = append(&mut v, &conv, &AiEntry::user(100, manual("extra"))).unwrap();
    let before = v.ai_parts_read();
    cached.sync(&v, &conv).unwrap();
    assert_eq!(v.ai_parts_read() - before, 1);
    assert_eq!(
        cached.entries.ids.last().map(String::as_str),
        Some(extra_id.as_str())
    );
    assert_eq!(cached.entries.list.len(), 11);

    // load_open reads only from the hinted response onward (assistant + extra user = 2 parts).
    let before = v.ai_parts_read();
    let open = Entries::load_open(&v, &conv, Some(&last_assistant)).unwrap();
    assert_eq!(v.ai_parts_read() - before, 2);
    assert_eq!(open.ids[0], last_assistant);

    // Deleting an earlier entry forces a full reload on sync and falls back in load_open when the
    // hinted response is gone.
    v.ai_delete_entries_from(&conv, &last_user).unwrap();
    let before = v.ai_parts_read();
    cached.sync(&v, &conv).unwrap();
    assert_eq!(v.ai_parts_read() - before, 8);
    assert_eq!(cached.entries.list.len(), 8);

    let before = v.ai_parts_read();
    let fallback = Entries::load_open(&v, &conv, Some(&last_assistant)).unwrap();
    assert_eq!(v.ai_parts_read() - before, 8);
    assert_eq!(fallback.list.len(), 8);

    // Deleting every remaining entry also invalidates the cache back to empty.
    v.ai_delete_entries_from(&conv, &first_user).unwrap();
    cached.sync(&v, &conv).unwrap();
    assert!(cached.entries.list.is_empty());
}

#[tokio::test]
async fn cached_entries_reload_after_a_lock_and_unlock() {
    let f = Fixture::new(vec![]).await;
    let (conv, first_user, _) = seed_history(&f, 1);
    let mut v = lock(&f.vault);
    let mut cached = CachedEntries::load(&v, &conv).unwrap();
    let reply = cached.entries.ids[1].clone();
    v.ai_delete_entries_from(&conv, &reply).unwrap();
    v.lock();
    v.unlock(PW).unwrap();
    let extra = append(&mut v, &conv, &AiEntry::user(100, manual("extra"))).unwrap();

    cached.sync(&v, &conv).unwrap();
    assert_eq!(cached.entries.ids, [first_user, extra]);
}
