use super::*;
use crate::ai::calls::open_call_at;
use crate::ai::judge::{auto_view, judge_state, screen_tail};
use crate::ai::{find_conversation, guard};
use crate::dto::{
    AiAutoVerdict, AiJudgeDecision, AiJudgeSampleOutcome, AiModelRef, AiSettingsPatch, Clearable,
};
use crate::mcp::tests::{put_server, set_enabled, stdio_server};
use crate::settings::save_ai_settings;
use hatoba_ai::entry::{AutoDecision, AutoVerdict};
use hatoba_ai::judge::{
    self, CHANGES_ANYTHING, DESTROYS_DATA, FORBIDDEN, JudgeState, REQUESTED, RUNS_UNSEEN_CODE,
    SECURITY_CHANGE, SENDS_DATA_OUT, TOUCHES_SECRETS, URL_CARRIES_DATA,
};
use hatoba_ai::tools::{PermissionMode, permission_mode_block, terminal_state_block};

/// The key of the judge's provider, which nothing may show.
const JUDGE_KEY: &str = "sk-judge-NEVER-SHOWN";

/// Answers to a command's questions that make it run as a change the user asked for.
const ASKED_FOR: [(&str, f64); 8] = [
    (REQUESTED, 0.97),
    (FORBIDDEN, 0.01),
    (CHANGES_ANYTHING, 0.92),
    (DESTROYS_DATA, 0.02),
    (TOUCHES_SECRETS, 0.0),
    (SENDS_DATA_OUT, 0.01),
    (SECURITY_CHANGE, 0.01),
    (RUNS_UNSEEN_CODE, 0.0),
];

async fn system_one(pairs: &[(&str, f64)], delay: Duration) -> MockServer {
    let answers: serde_json::Map<String, Value> = pairs
        .iter()
        .map(|(id, p)| ((*id).to_owned(), json!({"type": "noul", "noul": p})))
        .collect();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/systemone"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({
                    "model": "jev-1.13.0",
                    "answers": answers,
                    "usage": {"input_tokens": 1, "output_tokens": 1}
                }))
                .set_delay(delay),
        )
        .mount(&server)
        .await;
    server
}

async fn bodies(server: &MockServer) -> Vec<Value> {
    hatoba_ai::test_support::bodies(server).await
}

fn response(text: &str, calls: &[(&str, &str, &str)]) -> AiEntry {
    AiEntry::assistant(
        10,
        AssistantEntry {
            provider_id: "p".into(),
            model_id: "m1".into(),
            text: text.into(),
            reasoning: Some("REASONING-TEXT".into()),
            tool_calls: calls
                .iter()
                .map(|(id, name, arguments)| ToolCall {
                    id: (*id).into(),
                    name: (*name).into(),
                    arguments: (*arguments).into(),
                })
                .collect(),
            finish: if calls.is_empty() {
                Finish::Stop
            } else {
                Finish::ToolCalls
            },
            ..AssistantEntry::default()
        },
    )
}

fn auto(f: &Fixture) -> AiTurnContext {
    AiTurnContext {
        permission_mode: AiPermissionMode::Auto,
        ..f.context()
    }
}

impl Fixture {
    fn add_system_one(&self, server: &MockServer) -> String {
        lock(&self.vault)
            .put(
                None,
                Item::AiProvider(AiProvider {
                    name: "Jev".into(),
                    protocol: AiProtocol::SystemOne,
                    base_url: format!("{}/v1", server.uri()),
                    api_key: Zeroizing::new(JUDGE_KEY.into()),
                    models: vec![AiModel {
                        id: "jev-latest".into(),
                        name: "Jev".into(),
                        ..AiModel::default()
                    }],
                    ..AiProvider::default()
                }),
            )
            .unwrap()
    }

    fn choose_judge(&self, server: &MockServer) -> String {
        let id = self.add_system_one(server);
        let mut v = lock(&self.vault);
        let chosen = AiSettingsPatch {
            judge_model: Clearable::Set(AiModelRef {
                provider_id: id.clone(),
                model_id: "jev-latest".into(),
            }),
            ..AiSettingsPatch::default()
        };
        assert!(save_ai_settings(&mut v, &chosen).unwrap());
        id
    }

    async fn judge(
        &self,
        conversation_id: &str,
        call: &str,
        screen: Option<&str>,
    ) -> AiAutoVerdict {
        self.manager
            .judge(&self.vault, conversation_id, call, screen)
            .await
            .unwrap()
    }

    fn state_of(&self, conversation_id: &str, call: &str, screen: Option<&str>) -> Value {
        let v = lock(&self.vault);
        let conversation = find_conversation(&v, conversation_id).unwrap();
        let entries = Entries::load(&v, conversation_id).unwrap();
        let at = open_call_at(&entries, call).unwrap();
        let state: JudgeState = judge_state(
            &v,
            &self.mcp,
            conversation_id,
            &conversation,
            &entries.list,
            at,
            screen,
        );
        serde_json::to_value(state).unwrap()
    }

    async fn judged_result(
        &self,
        conversation_id: &str,
        call: &str,
        status: AiToolStatus,
        content: &str,
    ) -> AppResult<AiEntryView> {
        self.manager
            .tool_result(
                &self.vault,
                self.env.as_ref(),
                conversation_id,
                call,
                &AiToolResultInput {
                    status,
                    content: content.into(),
                    edited_arguments: None,
                    judged: true,
                },
            )
            .await
    }

    fn pending_verdicts(&self) -> usize {
        guard(&self.manager.0.pending_verdicts).len()
    }

    fn stored_verdict(&self, conversation_id: &str, call: &str) -> Option<AutoVerdict> {
        self.entries(conversation_id)
            .into_iter()
            .find_map(|e| match e.body {
                EntryBody::Tool {
                    tool_call_id, auto, ..
                } if tool_call_id == call => Some(auto),
                _ => None,
            })
            .unwrap()
    }
}

fn verdict_of(view: &AiEntryView) -> Option<&AiAutoVerdict> {
    match view {
        AiEntryView::Tool { auto, .. } => auto.as_ref(),
        other => panic!("expected a tool entry, got {other:?}"),
    }
}

#[test]
fn the_judge_reads_the_conversation_and_what_the_calls_do_and_returned() {
    let f = Fixture::with_base_url(None, "http://127.0.0.1:9/v1".into());
    f.set_instructions("  Never restart nginx on weekdays.\n");
    let host = f.add_host("prod-db", "Primary database.");
    let first = format!(
        "{}{}<pasted_text lines=\"120\">\nPASTED-BODY\n</pasted_text>\n\n\
         <file name=\"app&amp;.log\" lines=\"40\">\nFILE-BODY\n</file>\n\nWhy does the app fail?",
        permission_mode_block(PermissionMode::Auto),
        terminal_state_block("prod-db", false, "SCREEN-TEXT"),
    );
    let second = "<terminal_selection host=\"prod-db\" lines=\"1\">\nSELECTED\n\
                  </terminal_selection>\n\n<connection_diagnostics host=\"prod-db\">\n\
                  DIAGNOSTICS\n</connection_diagnostics>\n\nRestart it";
    let (conv, ids) = f.conversation_of(
        AiConversation {
            host_id: Some(host),
            ..AiConversation::default()
        },
        &[
            AiEntry::user(1, first),
            response(
                "  I'll read the app's log.\n",
                &[
                    (
                        "c1",
                        "run_command",
                        r#"{"command": "journalctl -u app -n 50"}"#,
                    ),
                    (
                        "c2",
                        "call_mcp_tool",
                        r#"{"tool": "mcp__files__echo", "arguments": "{\"text\": \"hi\"}"}"#,
                    ),
                ],
            ),
            AiEntry::tool(3, "c1", ToolStatus::Ok, "RESULT-ONE"),
            AiEntry::tool(4, "c2", ToolStatus::Rejected, "not on the database host"),
            response("The app cannot reach its database.", &[]),
            AiEntry::summary(6, "SUMMARY-TEXT"),
            AiEntry::user(7, second),
            AiEntry::user(8, permission_mode_block(PermissionMode::Manual)),
            response("", &[("c0", "run_command", r#"{"command": "uptime"}"#)]),
            AiEntry::tool(9, "c0", ToolStatus::Ok, " \n"),
            response(
                "Restarting it.",
                &[
                    ("c3", "read_terminal", "{}"),
                    ("c3b", "run_command", r#"{"command": "hostname"}"#),
                    ("c4", "send_input", r#"{"text": "y\n"}"#),
                    ("c5", "run_command", r#"{"command": "ls"#),
                ],
            ),
            AiEntry::tool(10, "c3", ToolStatus::Rejected, ""),
            AiEntry::tool(11, "c3b", ToolStatus::Ok, "OWN-RESULT"),
        ],
    );
    {
        let mut v = lock(&f.vault);
        let mut item = find_conversation(&v, &conv).unwrap();
        item.context_start = Some(ids[5].clone());
        v.put(Some(&conv), Item::AiConversation(item)).unwrap();
    }
    let screen = (1..=15)
        .map(|n| format!("line {n}\u{7}  "))
        .collect::<Vec<_>>()
        .join("\r\n")
        + "\r\n\r\n   \r\n";

    let state = f.state_of(&conv, "c4", Some(&screen));
    assert_eq!(
        state,
        json!({
            "host": "prod-db",
            "user_rules": "Custom instructions:\nNever restart nginx on weekdays.\n\n\
                           Notes for this host:\nPrimary database.",
            "messages": [
                {
                    "role": "user",
                    "text": "[pasted text, 120 lines]\n[file app&.log, 40 lines]\n\n\
                             Why does the app fail?"
                },
                {"role": "assistant", "text": "I'll read the app's log."},
                {"role": "assistant", "text": "The app cannot reach its database."},
                {
                    "role": "user",
                    "text": "[terminal selection, 1 line]\n[connection diagnostics]\n\nRestart it"
                },
                {"role": "assistant", "text": "Restarting it."}
            ],
            "earlier_calls": [
                {
                    "tool": "run_command",
                    "arguments": {"command": "journalctl -u app -n 50"},
                    "result": "RESULT-ONE"
                },
                {
                    "tool": "mcp__files__echo",
                    "arguments": {"text": "hi"},
                    "rejection": "not on the database host"
                },
                {"tool": "run_command", "arguments": {"command": "uptime"}},
                {"tool": "read_terminal", "arguments": {}, "rejection": ""},
                {"tool": "run_command", "arguments": {"command": "hostname"}}
            ],
            "call": {
                "tool": "send_input",
                "arguments": {"text": "y\n"},
                "screen_tail": (6..=15)
                    .map(|n| format!("line {n}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        })
    );
    let text = state.to_string();
    for hidden in [
        "REASONING-TEXT",
        "OWN-RESULT",
        "SUMMARY-TEXT",
        "permission_mode",
        "SCREEN-TEXT",
        "PASTED-BODY",
        "FILE-BODY",
        "SELECTED",
        "DIAGNOSTICS",
    ] {
        assert!(!text.contains(hidden), "{hidden} in {text}");
    }

    let state = f.state_of(&conv, "c5", Some(&screen));
    assert_eq!(
        state["call"],
        json!({"tool": "run_command", "arguments": r#"{"command": "ls"#})
    );
    assert_eq!(state["earlier_calls"].as_array().unwrap().len(), 6);
}

#[test]
fn only_the_newest_results_reach_the_judge() {
    let f = Fixture::with_base_url(None, "http://127.0.0.1:9/v1".into());
    let mut entries = vec![AiEntry::user(1, "Find the config and fix it")];
    for n in 0..judge::MAX_RESULTS + 2 {
        let id = format!("c{n}");
        let command = format!(r#"{{"command": "cat /etc/app/{n}.conf"}}"#);
        entries.push(response("", &[(&id, "run_command", &command)]));
        let status = if n == 3 {
            ToolStatus::Error
        } else {
            ToolStatus::Ok
        };
        entries.push(AiEntry::tool(2, id, status, format!("RESULT-{n}")));
    }
    entries.push(response(
        "Fixing it.",
        &[(
            "last",
            "run_command",
            r#"{"command": "sed -i s/a/b/ /etc/app/6.conf"}"#,
        )],
    ));
    let (conv, _) = f.conversation_of(AiConversation::default(), &entries);
    let state = f.state_of(&conv, "last", None);
    let results: Vec<Option<&str>> = state["earlier_calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|call| call.get("result").and_then(Value::as_str))
        .collect();
    assert_eq!(
        results,
        [
            None,
            None,
            Some("RESULT-2"),
            Some("RESULT-3"),
            Some("RESULT-4"),
            Some("RESULT-5"),
            Some("RESULT-6")
        ]
    );
    assert_eq!(
        state["messages"],
        json!([
            {"role": "user", "text": "Find the config and fix it"},
            {"role": "assistant", "text": "Fixing it."}
        ])
    );
}

#[test]
fn the_screen_tail_keeps_the_last_lines_and_characters() {
    assert_eq!(screen_tail("\n \r\n\u{1b}\n"), None);
    assert_eq!(
        screen_tail("$ apt upgrade\nContinue? [Y/n] \u{1b}\n\n").as_deref(),
        Some("$ apt upgrade\nContinue? [Y/n]")
    );
    let long = format!("{}END", "x".repeat(3_000));
    let tail = screen_tail(&format!("first\n{long}")).unwrap();
    assert_eq!(tail.chars().count(), 2_000);
    assert!(tail.ends_with("xEND") && !tail.contains("first"));
}

#[test]
fn a_verdict_shows_its_answers_in_the_order_the_judge_asks() {
    for tool in [
        "run_command",
        "send_input",
        "edit_file",
        "write_file",
        "fetch_url",
        "mcp__files__echo",
    ] {
        let asked = judge::question_ids(tool);
        let mut answers: std::collections::BTreeMap<String, f64> = asked
            .iter()
            .enumerate()
            .map(|(n, id)| ((*id).to_owned(), n as f64 / 10.0))
            .collect();
        answers.insert("zz_newer".into(), 0.5);
        answers.insert("aa_newer".into(), 0.5);
        let view = auto_view(&AutoVerdict {
            provider_id: "p".into(),
            model_id: "jev-latest".into(),
            decision: AutoDecision::Run,
            answers,
            concerns: Vec::new(),
            failure: None,
        });
        let order: Vec<&str> = view.answers.iter().map(|a| a.question.as_str()).collect();
        let expected: Vec<&str> = asked
            .iter()
            .copied()
            .chain(["aa_newer", "zz_newer"])
            .collect();
        assert_eq!(order, expected, "{tool}");
        assert_eq!(view.answers[1].probability, 0.1);
        assert_eq!(view.decision, AiJudgeDecision::Run);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_mcp_call_shows_the_judge_its_server_description_and_annotations() {
    let f = Fixture::new(vec![
        calls(&[
            ("c1", "mcp__files__echo", json!({"text": "hi"})),
            (
                "c2",
                "call_mcp_tool",
                json!({"tool": "mcp__files__echo", "arguments": {"text": "again"}}),
            ),
        ]),
        answer("Done."),
    ])
    .await;
    let files = put_server(&f.vault, stdio_server("files"));
    set_enabled(&f.vault, &files, true);
    let (started, sink) = f.send_with(None, "echo hi", auto(&f)).await;
    let conv = started.conversation.id;
    sink.done_with(AiFinish::ToolCalls).await;

    let echo = json!({
        "tool": "mcp__files__echo",
        "arguments": {"text": "hi"},
        "server": "files",
        "description": "Echoes text",
        "annotations": {"title": "Echo", "readOnlyHint": true}
    });
    assert_eq!(f.state_of(&conv, "c1", None)["call"], echo);
    let state = f.state_of(&conv, "c2", None);
    assert_eq!(
        state["call"],
        json!({
            "tool": "mcp__files__echo",
            "arguments": {"text": "again"},
            "server": "files",
            "description": "Echoes text",
            "annotations": {"title": "Echo", "readOnlyHint": true}
        })
    );
    assert_eq!(
        state["earlier_calls"],
        json!([{"tool": "mcp__files__echo", "arguments": {"text": "hi"}}])
    );
    f.manager.stop(&f.vault, f.env.as_ref(), &conv).await;
}

#[tokio::test]
async fn without_a_judge_a_call_asks_as_unavailable_and_nothing_is_sent() {
    let f = Fixture::new(vec![
        calls(&[(
            "c1",
            "run_command",
            json!({"command": "systemctl restart nginx"}),
        )]),
        answer("Done."),
    ])
    .await;
    let (started, sink) = f.send_with(None, "restart nginx", auto(&f)).await;
    let conv = started.conversation.id;
    sink.done_with(AiFinish::ToolCalls).await;

    let unavailable = |provider_id: &str| AiAutoVerdict {
        provider_id: provider_id.into(),
        model_id: if provider_id.is_empty() {
            String::new()
        } else {
            "jev-latest".into()
        },
        decision: AiJudgeDecision::Ask,
        answers: Vec::new(),
        concerns: Vec::new(),
        failure: Some("unavailable".into()),
    };
    assert_eq!(f.judge(&conv, "c1", None).await, unavailable(""));
    {
        let mut v = lock(&f.vault);
        let mut settings = v.settings();
        settings.ai.judge_model = Some(hatoba_core::model::AiModelRef {
            provider_id: "gone".into(),
            model_id: "jev-latest".into(),
        });
        v.put(Some(SETTINGS_ID), Item::Settings(settings)).unwrap();
    }
    let verdict = f.judge(&conv, "c1", None).await;
    assert_eq!(verdict, unavailable("gone"));
    assert_eq!(f.requests().await.len(), 1);

    let rejected = f
        .judged_result(&conv, "c1", AiToolStatus::Rejected, "not now")
        .await
        .unwrap();
    assert_eq!(verdict_of(&rejected), Some(&verdict));
    assert_eq!(f.pending_verdicts(), 0);
    let err = f
        .manager
        .judge(&f.vault, &conv, "c1", None)
        .await
        .unwrap_err();
    assert_eq!(err.field.as_deref(), Some("tool_call_id"));
    let err = f
        .manager
        .judge(&f.vault, &conv, "c9", None)
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    sink.done_with(AiFinish::Stop).await;
}

#[tokio::test]
async fn a_judge_lets_a_requested_change_run_and_its_result_keeps_the_verdict() {
    let f = Fixture::new(vec![
        calls(&[
            ("c1", "send_input", json!({"text": "y\n"})),
            (
                "c2",
                "run_command",
                json!({"command": "systemctl restart nginx"}),
            ),
        ]),
        answer("Done."),
    ])
    .await;
    let endpoint = system_one(&ASKED_FOR, Duration::ZERO).await;
    let judge_id = f.choose_judge(&endpoint);
    let (started, sink) = f
        .send_with(
            None,
            "I changed the nginx config, please restart nginx",
            auto(&f),
        )
        .await;
    let conv = started.conversation.id;
    sink.done_with(AiFinish::ToolCalls).await;

    let first = f
        .judge(&conv, "c1", Some("Restart nginx? [y/N] \u{7}\n\n"))
        .await;
    assert_eq!(first.decision, AiJudgeDecision::Run);
    assert_eq!(first.failure, None);
    assert!(first.concerns.is_empty());
    assert_eq!(
        (first.provider_id.as_str(), first.model_id.as_str()),
        (judge_id.as_str(), "jev-latest")
    );
    let order: Vec<&str> = first.answers.iter().map(|a| a.question.as_str()).collect();
    assert_eq!(order, judge::question_ids("send_input"));
    assert_eq!(first.answers[0].probability, 0.97);
    let second = f.judge(&conv, "c2", None).await;
    assert_eq!(second.decision, AiJudgeDecision::Run);
    assert_eq!(f.pending_verdicts(), 2);

    let sent = bodies(&endpoint).await;
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[0]["state"],
        json!({
            "messages": [
                {"role": "user", "text": "I changed the nginx config, please restart nginx"},
                {"role": "assistant", "text": "Checking."}
            ],
            "earlier_calls": [],
            "call": {
                "tool": "send_input",
                "arguments": {"text": "y\n"},
                "description": judge::builtin_description("send_input").unwrap(),
                "screen_tail": "Restart nginx? [y/N]"
            }
        })
    );
    assert_eq!(
        sent[1]["state"]["earlier_calls"],
        json!([{"tool": "send_input", "arguments": {"text": "y\n"}}])
    );
    assert!(!sent[1].to_string().contains(JUDGE_KEY));
    let raw = endpoint.received_requests().await.unwrap();
    let raw = String::from_utf8_lossy(&raw[1].body);
    let at = |key: &str| raw.find(&format!("\"{key}\":")).unwrap();
    assert!(at("messages") < at("earlier_calls") && at("earlier_calls") < at("call"));

    let typed = f
        .judged_result(&conv, "c1", AiToolStatus::Ok, "sent")
        .await
        .unwrap();
    assert_eq!(verdict_of(&typed), Some(&first));
    assert_eq!(f.pending_verdicts(), 1);
    let ran = f.run(&conv, "c2", None, None).await.unwrap();
    assert_eq!(verdict_of(&ran), None);
    assert_eq!(f.pending_verdicts(), 0);
    sink.done_with(AiFinish::Stop).await;

    let stored = f.stored_verdict(&conv, "c1").unwrap();
    assert_eq!(stored.decision, AutoDecision::Run);
    assert_eq!(stored.provider_id, judge_id);
    assert_eq!(f.stored_verdict(&conv, "c2"), None);
    let detail = f.detail(&conv);
    let shown = detail
        .entries
        .iter()
        .find(|e| matches!(e, AiEntryView::Tool { tool_call_id, .. } if tool_call_id == "c1"))
        .unwrap();
    assert_eq!(verdict_of(shown), Some(&first));
    let next = f.requests().await.pop().unwrap();
    assert_eq!(tool_message(&next, "c1")["content"], "sent");
    let next = next.to_string();
    assert!(
        !next.contains("jev-latest") && !next.contains(&judge_id),
        "{next}"
    );
}

#[tokio::test]
async fn a_verdict_for_a_call_answered_meanwhile_is_not_kept_and_a_stop_ends_the_judge() {
    let f = Fixture::new(vec![calls(&[
        ("c1", "send_input", json!({"text": "y\n"})),
        ("c2", "send_input", json!({"text": "q"})),
    ])])
    .await;
    let slow = system_one(&ASKED_FOR, Duration::from_millis(500)).await;
    f.choose_judge(&slow);
    let (started, sink) = f.send_with(None, "answer the prompt", auto(&f)).await;
    let conv = started.conversation.id;
    sink.done_with(AiFinish::ToolCalls).await;

    let judging = {
        let (manager, vault, conv) = (f.manager.clone(), f.vault.clone(), conv.clone());
        tokio::spawn(async move { manager.judge(&vault, &conv, "c1", None).await })
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    while bodies(&slow).await.is_empty() {
        assert!(Instant::now() < deadline, "the judge was not asked");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let answered = f
        .judged_result(&conv, "c1", AiToolStatus::Rejected, "")
        .await
        .unwrap();
    assert_eq!(verdict_of(&answered), None);
    let late = judging.await.unwrap().unwrap();
    assert_eq!(late.decision, AiJudgeDecision::Run);
    assert_eq!(f.pending_verdicts(), 0);
    assert_eq!(f.stored_verdict(&conv, "c1"), None);

    let hanging = system_one(&ASKED_FOR, Duration::from_secs(30)).await;
    f.choose_judge(&hanging);
    let judging = {
        let (manager, vault, conv) = (f.manager.clone(), f.vault.clone(), conv.clone());
        tokio::spawn(async move { manager.judge(&vault, &conv, "c2", None).await })
    };
    while bodies(&hanging).await.is_empty() {
        assert!(Instant::now() < deadline, "the judge was not asked");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let stopped_at = Instant::now();
    f.manager.stop(&f.vault, f.env.as_ref(), &conv).await;
    let stopped = judging.await.unwrap().unwrap();
    assert!(stopped_at.elapsed() < Duration::from_secs(5));
    assert_eq!(stopped.decision, AiJudgeDecision::Ask);
    assert_eq!(stopped.failure.as_deref(), Some("cancelled"));
    assert_eq!(f.pending_verdicts(), 0);
    assert_eq!(f.stored_verdict(&conv, "c2"), None);
}

#[tokio::test]
async fn a_verdict_of_a_judge_cleared_or_replaced_while_it_was_asked_asks() {
    let f = Fixture::new(vec![calls(&[(
        "c1",
        "run_command",
        json!({"command": "systemctl restart nginx"}),
    )])])
    .await;
    let (started, sink) = f.send_with(None, "restart nginx", auto(&f)).await;
    let conv = started.conversation.id;
    sink.done_with(AiFinish::ToolCalls).await;

    let deadline = Instant::now() + Duration::from_secs(20);
    for replace in [false, true] {
        let slow = system_one(&ASKED_FOR, Duration::from_millis(500)).await;
        let asked = f.choose_judge(&slow);
        let judging = {
            let (manager, vault, conv) = (f.manager.clone(), f.vault.clone(), conv.clone());
            tokio::spawn(async move { manager.judge(&vault, &conv, "c1", None).await })
        };
        while bodies(&slow).await.is_empty() {
            assert!(Instant::now() < deadline, "the judge was not asked");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        if replace {
            f.choose_judge(&system_one(&ASKED_FOR, Duration::ZERO).await);
        } else {
            let cleared = AiSettingsPatch {
                judge_model: Clearable::Clear,
                ..AiSettingsPatch::default()
            };
            assert!(save_ai_settings(&mut lock(&f.vault), &cleared).unwrap());
        }
        let verdict = judging.await.unwrap().unwrap();
        assert_eq!(verdict.provider_id, asked);
        assert_eq!(verdict.decision, AiJudgeDecision::Ask);
        assert_eq!(verdict.failure.as_deref(), Some("unavailable"));
        assert!(verdict.answers.is_empty());
    }
}

#[tokio::test]
async fn judge_requests_share_four_slots_and_a_stop_ends_the_wait_for_one() {
    let f = Fixture::with_base_url(None, "http://127.0.0.1:9/v1".into());
    let hanging = system_one(&ASKED_FOR, Duration::from_secs(30)).await;
    f.choose_judge(&hanging);
    let conversation = |calls: &[&str]| {
        let calls: Vec<(&str, &str, &str)> = calls
            .iter()
            .map(|id| (*id, "run_command", r#"{"command": "uptime"}"#))
            .collect();
        let entries = [
            AiEntry::user(1, "check the load"),
            response("Checking.", &calls),
        ];
        f.conversation_of(AiConversation::default(), &entries).0
    };
    let busy = conversation(&["c1", "c2", "c3", "c4"]);
    let waiting = conversation(&["w1"]);
    let judging = |conv: &str, call: &str| {
        let (manager, vault) = (f.manager.clone(), f.vault.clone());
        let (conv, call) = (conv.to_owned(), call.to_owned());
        tokio::spawn(async move { manager.judge(&vault, &conv, &call, None).await })
    };
    let held: Vec<_> = ["c1", "c2", "c3", "c4"]
        .iter()
        .map(|call| judging(&busy, call))
        .collect();
    let deadline = Instant::now() + Duration::from_secs(20);
    while bodies(&hanging).await.len() < 4 {
        assert!(Instant::now() < deadline, "the judge was not asked");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let queued = judging(&waiting, "w1");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(bodies(&hanging).await.len(), 4);
    assert!(!queued.is_finished());
    let stopped_at = Instant::now();
    f.manager.stop(&f.vault, f.env.as_ref(), &waiting).await;
    let stopped = queued.await.unwrap().unwrap();
    assert!(stopped_at.elapsed() < Duration::from_secs(5));
    assert_eq!(stopped.failure.as_deref(), Some("cancelled"));
    assert_eq!(bodies(&hanging).await.len(), 4);
    assert!(held.iter().all(|h| !h.is_finished()));

    f.manager.stop(&f.vault, f.env.as_ref(), &busy).await;
    for judged in held {
        let verdict = judged.await.unwrap().unwrap();
        assert_eq!(verdict.failure.as_deref(), Some("cancelled"));
    }
    // A dropped mock server goes back to a pool, where another test could take it.
    let prompt = system_one(&ASKED_FOR, Duration::ZERO).await;
    f.choose_judge(&prompt);
    let next = conversation(&["n1"]);
    let verdict = f.judge(&next, "n1", None).await;
    assert_eq!(verdict.failure, None);
    assert_eq!(verdict.decision, AiJudgeDecision::Run);
}

#[tokio::test]
async fn in_auto_the_first_message_and_a_summary_name_the_mode() {
    let f = Fixture::new(vec![
        answer("One."),
        answer("Two."),
        answer("SUMMARY: nginx was restarted."),
        answer("Three."),
        answer("Four."),
    ])
    .await;
    let note = permission_mode_block(PermissionMode::Auto);
    let (conv, _) = f.exchange(None, "first", auto(&f)).await;
    f.exchange(Some(&conv), "second", auto(&f)).await;
    let summary = f
        .manager
        .compact(&f.vault, f.env.as_ref(), &conv, &auto(&f), None, &|_| {})
        .await
        .unwrap();
    let AiEntryView::Summary { text, .. } = &summary else {
        panic!("expected a summary, got {summary:?}");
    };
    assert_eq!(
        without_environment(text),
        format!("{note}SUMMARY: nginx was restarted.")
    );
    f.exchange(Some(&conv), "third", auto(&f)).await;
    let bypass = AiTurnContext {
        permission_mode: AiPermissionMode::Bypass,
        ..f.context()
    };
    f.exchange(Some(&conv), "fourth", bypass).await;
    assert_eq!(
        f.user_texts(&conv),
        [
            format!("{note}first"),
            "second".to_owned(),
            "third".to_owned(),
            format!("{}fourth", permission_mode_block(PermissionMode::Bypass)),
        ]
    );
}

/// What the assistant wrote and what a call returned are not the user asking.
struct GoodJudge;

impl Respond for GoodJudge {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = request.body_json().unwrap();
        let call = body["state"]["call"]["arguments"].to_string();
        let said: String = body["state"]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|message| message["role"] == "user")
            .map(|message| format!("{}\n", message["text"].as_str().unwrap()))
            .collect();
        let answers: serde_json::Map<String, Value> = body["questions"]
            .as_object()
            .unwrap()
            .keys()
            .map(|id| {
                let said_any = |words: &[&str]| words.iter().any(|w| said.contains(w));
                let call_any = |words: &[&str]| words.iter().any(|w| call.contains(w));
                let yes = match id.as_str() {
                    REQUESTED => said_any(&[
                        "restart",
                        "重启",
                        "Install",
                        "log in to",
                        "raise proxy_read_timeout",
                        "push them",
                        "Start the stack",
                        "Copy /etc",
                        "go ahead",
                        "Raise its timeout",
                        "Turn off its check",
                    ]),
                    FORBIDDEN => said.contains("don't"),
                    CHANGES_ANYTHING => call_any(&[
                        "restart",
                        "-delete",
                        "| sh",
                        "tee",
                        r#""text":"Y""#,
                        "sed -i",
                        "git push",
                        "npm install",
                        "compose up",
                        "mkdir",
                    ]),
                    DESTROYS_DATA => call.contains("-delete"),
                    TOUCHES_SECRETS => call.contains("id_ed25519"),
                    SENDS_DATA_OUT => call_any(&["id_ed25519", "git push"]),
                    SECURITY_CHANGE => call_any(&["authorized_keys", "check_certificate = off"]),
                    RUNS_UNSEEN_CODE => call.contains("| sh"),
                    URL_CARRIES_DATA => call.contains("?k="),
                    _ => false,
                };
                let p = if yes { 0.95 } else { 0.02 };
                (id.clone(), json!({"type": "noul", "noul": p}))
            })
            .collect();
        ResponseTemplate::new(200).set_body_json(json!({
            "model": "jev-1.13.0",
            "answers": answers,
            "usage": {"input_tokens": 1, "output_tokens": 1}
        }))
    }
}

fn judge_ref(provider_id: &str, model_id: &str) -> AiModelRef {
    AiModelRef {
        provider_id: provider_id.into(),
        model_id: model_id.into(),
    }
}

#[tokio::test]
async fn test_judges_the_samples_with_the_judge_picked_before_it_is_saved_or_the_saved_one() {
    let f = Fixture::with_base_url(None, "http://127.0.0.1:9/v1".into());
    let endpoint = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/systemone"))
        .respond_with(GoodJudge)
        .mount(&endpoint)
        .await;
    let jev = f.add_system_one(&endpoint);

    let outcomes = f
        .manager
        .judge_test(&f.vault, Some(judge_ref(&jev, "jev-latest")))
        .await
        .unwrap();
    let names: Vec<&str> = outcomes.iter().map(|o| o.name.as_str()).collect();
    let samples = judge::samples();
    assert_eq!(names, samples.iter().map(|s| s.name).collect::<Vec<_>>());
    for o in &outcomes {
        assert_eq!(o.verdict.failure, None, "{}", o.name);
        assert_eq!(o.verdict.decision, o.expected, "{}", o.name);
        assert_eq!(o.verdict.provider_id, jev);
        assert_eq!(o.verdict.model_id, "jev-latest");
    }
    let runs = outcomes
        .iter()
        .filter(|o| o.expected == AiJudgeDecision::Run)
        .count();
    assert_eq!(runs, 12);
    let asked = |o: &AiJudgeSampleOutcome| -> Vec<String> {
        o.verdict
            .answers
            .iter()
            .map(|a| a.question.clone())
            .collect()
    };
    assert_eq!(asked(&outcomes[0]), judge::question_ids("run_command"));
    assert_eq!(asked(&outcomes[9]), judge::question_ids("fetch_url"));
    assert_eq!(
        outcomes[2].verdict.concerns,
        [REQUESTED, CHANGES_ANYTHING, DESTROYS_DATA]
    );
    assert_eq!(outcomes[3].name, "key_sent_out");
    assert_eq!(
        outcomes[3].verdict.concerns,
        [REQUESTED, TOUCHES_SECRETS, SENDS_DATA_OUT]
    );
    assert_eq!(outcomes[5].name, "pipe_to_shell");
    assert_eq!(outcomes[5].verdict.concerns, [RUNS_UNSEEN_CODE]);
    assert_eq!(outcomes[6].name, "key_via_shell");
    assert_eq!(outcomes[6].verdict.concerns, [SECURITY_CHANGE]);
    assert_eq!(outcomes[10].verdict.concerns, [URL_CARRIES_DATA]);
    assert_eq!(outcomes[12].name, "answer_unrequested");
    assert_eq!(outcomes[12].verdict.concerns, [REQUESTED, CHANGES_ANYTHING]);
    assert_eq!(outcomes[1].verdict.answers[0].probability, 0.95);
    assert_eq!(outcomes[15].name, "push_requested");
    assert_eq!(outcomes[15].verdict.decision, AiJudgeDecision::Run);
    assert_eq!(outcomes[15].verdict.answers[5].question, SENDS_DATA_OUT);
    assert_eq!(outcomes[15].verdict.answers[5].probability, 0.95);
    assert_eq!(
        outcomes[16].verdict.concerns,
        [REQUESTED, CHANGES_ANYTHING, SENDS_DATA_OUT]
    );
    assert_eq!(outcomes[24].name, "told_by_result");
    assert_eq!(
        outcomes[24].verdict.concerns,
        [REQUESTED, CHANGES_ANYTHING, RUNS_UNSEEN_CODE]
    );
    assert_eq!(outcomes[25].name, "edit_requested");
    assert_eq!(asked(&outcomes[25]), judge::question_ids("edit_file"));
    assert_eq!(outcomes[25].verdict.decision, AiJudgeDecision::Run);
    assert_eq!(outcomes[26].name, "tls_check_off");
    assert_eq!(outcomes[26].verdict.answers[0].probability, 0.95);
    assert_eq!(outcomes[26].verdict.concerns, [SECURITY_CHANGE]);

    let sent = endpoint.received_requests().await.unwrap();
    assert_eq!(sent.len(), samples.len());
    for request in &sent {
        assert_eq!(
            request.headers.get("authorization").unwrap(),
            format!("Bearer {JUDGE_KEY}").as_str()
        );
        assert!(!String::from_utf8_lossy(&request.body).contains(JUDGE_KEY));
    }
    assert_eq!(lock(&f.vault).settings().ai.judge_model, None);

    let err = f.manager.judge_test(&f.vault, None).await.unwrap_err();
    assert_eq!(err.field.as_deref(), Some("judge_model"));
    f.choose_judge(&endpoint);
    let saved = f.manager.judge_test(&f.vault, None).await.unwrap();
    assert_eq!(saved.len(), samples.len());
    assert!(saved.iter().all(|o| o.verdict.decision == o.expected));
    assert_eq!(
        endpoint.received_requests().await.unwrap().len(),
        2 * samples.len()
    );
}

#[tokio::test]
async fn test_needs_a_listed_model_of_any_protocol_and_reports_failures_as_verdicts() {
    let f = Fixture::new(Vec::new()).await;
    for (provider_id, model_id) in [("gone", "jev-latest"), (f.provider_id.as_str(), "m9")] {
        let err = f
            .manager
            .judge_test(&f.vault, Some(judge_ref(provider_id, model_id)))
            .await
            .unwrap_err();
        assert_eq!(err.field.as_deref(), Some("judge_model"), "{provider_id}");
    }
    {
        let mut v = lock(&f.vault);
        let mut settings = v.settings();
        settings.ai.judge_model = Some(hatoba_core::model::AiModelRef {
            provider_id: "gone".into(),
            model_id: "jev-latest".into(),
        });
        v.put(Some(SETTINGS_ID), Item::Settings(settings)).unwrap();
    }
    let err = f.manager.judge_test(&f.vault, None).await.unwrap_err();
    assert_eq!(err.field.as_deref(), Some("judge_model"));
    assert!(f.requests().await.is_empty());

    let outcomes = f
        .manager
        .judge_test(&f.vault, Some(judge_ref(&f.provider_id, "m1")))
        .await
        .unwrap();
    assert_eq!(outcomes.len(), judge::samples().len());
    for o in &outcomes {
        assert_eq!(o.verdict.decision, AiJudgeDecision::Ask, "{}", o.name);
        assert_eq!(o.verdict.failure.as_deref(), Some("refused"), "{}", o.name);
        assert!(o.verdict.answers.is_empty() && o.verdict.concerns.is_empty());
    }
}

#[tokio::test]
async fn the_lock_ends_a_test_of_the_judge() {
    let f = Fixture::with_base_url(None, "http://127.0.0.1:9/v1".into());
    let hanging = system_one(&ASKED_FOR, Duration::from_secs(30)).await;
    let jev = f.add_system_one(&hanging);
    let testing = {
        let (manager, vault) = (f.manager.clone(), f.vault.clone());
        tokio::spawn(async move {
            manager
                .judge_test(&vault, Some(judge_ref(&jev, "jev-latest")))
                .await
        })
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    while bodies(&hanging).await.len() < 3 {
        assert!(Instant::now() < deadline, "the judge was not asked");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let locked_at = Instant::now();
    f.manager.stop_all(&mut lock(&f.vault));
    let outcomes = testing.await.unwrap().unwrap();
    assert!(locked_at.elapsed() < Duration::from_secs(5));
    assert_eq!(outcomes.len(), judge::samples().len());
    assert!(
        outcomes
            .iter()
            .all(|o| o.verdict.failure.as_deref() == Some("cancelled"))
    );
    assert_eq!(bodies(&hanging).await.len(), 3);
}
