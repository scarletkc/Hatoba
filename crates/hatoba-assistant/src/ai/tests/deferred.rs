use super::*;
use crate::mcp::tests::{hanging_server, put_server, set_enabled, stdio_server};
use crate::mcp::{proxy_info, set_always_allow};
use hatoba_core::model::{McpServer, McpTransport};

/// Tools of the `big` mock server, the list of whose names stays within 2% of [`WINDOW`].
const BIG_TOOLS: usize = 40;
const WINDOW: u64 = 30_000;

fn mcp_reply(id: &Value, result: Value) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "application/json")
        .set_body_json(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

async fn http_mcp(name: &'static str, tools: Vec<Value>, reply: &'static str) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(path("/mcp"))
        .respond_with(move |request: &Request| {
            match request.method.as_str() {
                "GET" => return ResponseTemplate::new(405),
                "DELETE" => return ResponseTemplate::new(200),
                _ => {}
            }
            let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
            let Some(id) = body.get("id").cloned() else {
                return ResponseTemplate::new(202);
            };
            match body["method"].as_str().unwrap_or_default() {
                "initialize" => mcp_reply(
                    &id,
                    json!({
                        "protocolVersion": "2025-03-26",
                        "capabilities": {"tools": {}},
                        "serverInfo": {"name": name, "version": "1.0.0"}
                    }),
                )
                .insert_header("mcp-session-id", format!("{name}-1").as_str()),
                "tools/list" => mcp_reply(&id, json!({ "tools": tools.clone() })),
                "tools/call" => mcp_reply(
                    &id,
                    json!({"content": [{"type": "text", "text": format!(
                        "{reply} {}", body["params"]["name"].as_str().unwrap_or("?"))}]}),
                ),
                _ => mcp_reply(&id, json!({})),
            }
        })
        .mount(&server)
        .await;
    server
}

async fn big_mock() -> MockServer {
    let tools: Vec<Value> = (0..BIG_TOOLS)
        .map(|n| {
            json!({
                "name": format!("tool_{n:02}"),
                "description": format!("Padding tool {n:02}."),
                "inputSchema": {"type": "object",
                                "properties": {"value": {"type": "string"}},
                                "required": ["value"]}
            })
        })
        .collect();
    http_mcp("big", tools, "big").await
}

fn big_server(mock: &MockServer) -> McpServer {
    McpServer {
        name: "big".into(),
        transport: McpTransport::Http {
            url: format!("{}/mcp", mock.uri()),
            headers: Default::default(),
        },
        always_ask: false,
        updated_at: 0,
    }
}

/// The `big` mock must live on.
async fn servers(f: &Fixture) -> (String, String, MockServer) {
    let mock = big_mock().await;
    let files = put_server(&f.vault, stdio_server("files"));
    set_enabled(&f.vault, &files, true);
    let big = put_server(&f.vault, big_server(&mock));
    (files, big, mock)
}

fn user_text(entry: &AiEntry) -> &str {
    match &entry.body {
        EntryBody::User { text, .. } => text,
        other => panic!("expected a user entry, got {other:?}"),
    }
}

fn user_texts(f: &Fixture, conversation_id: &str) -> Vec<String> {
    f.entries(conversation_id)
        .iter()
        .filter(|e| matches!(e.body, EntryBody::User { .. }))
        .map(|e| without_environment(user_text(e)))
        .collect()
}

fn call_proxy(id: &str, tool: &str, arguments: Value) -> (String, String, Value) {
    (
        id.to_owned(),
        "call_mcp_tool".to_owned(),
        json!({"tool": tool, "arguments": arguments}),
    )
}

fn calls_of(list: &[(String, String, Value)]) -> ResponseTemplate {
    let list: Vec<(&str, &str, Value)> = list
        .iter()
        .map(|(id, name, args)| (id.as_str(), name.as_str(), args.clone()))
        .collect();
    calls(&list)
}

impl Sink {
    async fn tool_calls_done(&self, n: usize) {
        self.until("done with tool calls", |events| {
            events
                .iter()
                .filter(|e| {
                    **e == AiTurnEvent::Done {
                        finish: AiFinish::ToolCalls,
                    }
                })
                .count()
                >= n
        })
        .await;
    }
}

fn prefix(body: &Value) -> (String, String) {
    (
        serde_json::to_string(&body["tools"]).unwrap(),
        match body.get("system") {
            Some(system) => serde_json::to_string(system).unwrap(),
            None => system_of(body),
        },
    )
}

const BUILTIN: [&str; 11] = [
    "read_terminal",
    "run_command",
    "send_input",
    "read_file",
    "edit_file",
    "write_file",
    "grep",
    "glob",
    "fetch_url",
    "read_skill",
    "memory",
];

fn deferred_tools() -> Vec<String> {
    BUILTIN
        .iter()
        .chain(&["search_tools", "call_mcp_tool"])
        .map(|s| (*s).to_owned())
        .collect()
}

fn listed(servers: usize, tools: usize) -> String {
    format!("<mcp_tools servers=\"{servers}\" tools=\"{tools}\">\n")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_few_mcp_tools_are_listed_from_the_first_message_on() {
    let f = Fixture::new((0..5).map(|i| answer(&format!("Answer {i}."))).collect()).await;
    f.set_context_window(1_000_000);
    let files = put_server(&f.vault, stdio_server("files"));
    set_enabled(&f.vault, &files, true);
    let off = AiTurnContext {
        disabled_mcp_servers: vec![files],
        ..f.context()
    };
    let (conv, _) = f.exchange(None, "hello", f.context()).await;
    f.exchange(Some(&conv), "again", f.context()).await;
    f.exchange(Some(&conv), "and now?", off.clone()).await;
    f.exchange(Some(&conv), "still?", off).await;
    f.exchange(Some(&conv), "back?", f.context()).await;

    let texts = user_texts(&f, &conv);
    assert!(texts[0].starts_with(&manual(&listed(1, 5))), "{}", texts[0]);
    assert_eq!(texts[1], "again");
    assert!(texts[2].starts_with(&listed(0, 0)), "{}", texts[2]);
    assert_eq!(texts[3], "still?");
    assert!(texts[4].starts_with(&listed(1, 5)), "{}", texts[4]);

    let requests = f.requests().await;
    assert_eq!(tool_names(&requests[0]), deferred_tools());
    for request in &requests {
        assert_eq!(prefix(request), prefix(&requests[0]));
    }
    assert_eq!(user_messages(requests.last().unwrap()), sent_apart(&texts));
    f.mcp.shutdown().await;
}

#[tokio::test]
async fn without_mcp_tools_the_two_fixed_tools_are_offered_and_no_note_lists_any() {
    let f = Fixture::new(vec![
        calls(&[("c1", "search_tools", json!({"query": "github"}))]),
        answer("None."),
    ])
    .await;
    let (started, sink) = f.send(None, "any MCP tools?").await;
    let conv = started.conversation.id;
    sink.tool_calls_done(1).await;
    let c1 = f.run(&conv, "c1", None, None).await.unwrap();
    assert_eq!(
        view_content(&c1),
        (
            "c1",
            AiToolStatus::Ok,
            "This conversation has no MCP tools now."
        )
    );
    sink.ended().await;
    assert_eq!(user_texts(&f, &conv), [manual("any MCP tools?")]);
    assert_eq!(tool_names(&f.requests().await[0]), deferred_tools());
}

/// As Hatoba 0.7.3 to 0.9.2 stored it: MCP tools called by their own names, the servers recorded
/// with each reply, and an `mcp_change` note.
fn direct_conversation(f: &Fixture) -> String {
    let mut v = lock(&f.vault);
    let conv = v
        .put(
            None,
            Item::AiConversation(AiConversation {
                title: "old".into(),
                ..AiConversation::default()
            }),
        )
        .unwrap();
    let call = json!({"id": "old1", "type": "function",
                      "function": {"name": "mcp__files__echo", "arguments": "{\"text\":\"hi\"}"}});
    let entries = [
        json!({"created_at": 1, "role": "user", "text": manual("echo hi")}),
        json!({"created_at": 2, "role": "assistant", "provider_id": f.provider_id,
               "model_id": "m1", "text": "",
               "tool_calls": [{"id": "old1", "name": "mcp__files__echo",
                               "arguments": "{\"text\":\"hi\"}"}],
               "finish": "tool_calls",
               "raw": {"role": "assistant", "content": null, "tool_calls": [call],
                       "provider_note": "RAW-ONLY"},
               "terminal": true, "mcp_servers": ["files", "github"]}),
        json!({"created_at": 3, "role": "tool", "tool_call_id": "old1", "status": "ok",
               "content": "hi"}),
        json!({"created_at": 4, "role": "assistant", "provider_id": f.provider_id,
               "model_id": "m1", "text": "It said hi.", "finish": "stop",
               "terminal": true, "mcp_servers": ["files", "github"]}),
        json!({"created_at": 5, "role": "user", "text": format!("{CHANGE}and now?")}),
        json!({"created_at": 6, "role": "assistant", "provider_id": f.provider_id,
               "model_id": "m1", "text": "GitHub is gone.", "finish": "stop",
               "terminal": true, "mcp_servers": ["files"]}),
    ];
    for entry in entries {
        v.ai_append_entry(&conv, &entry.to_string()).unwrap();
    }
    conv
}

const CHANGE: &str = "<mcp_change available=\"0\" unavailable=\"1\">\nWith this message, the MCP \
     servers whose tools you can call changed. Replies before it had the tools offered then, so \
     what they said about MCP tools was true at the time.\nNo longer available:\n- GitHub\n\
     </mcp_change>\n\n";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_that_called_mcp_tools_by_their_names_goes_on_with_the_fixed_tools() {
    let f = Fixture::new(vec![
        // A model may go on calling a tool as the history does.
        calls(&[
            ("c1", "mcp__files__echo", json!({"text": "again"})),
            ("c2", "mcp__files__echo", json!({"text": 5})),
            ("c3", "mcp__github__list_issues", json!({})),
        ]),
        answer("Done."),
        answer("Forked."),
        answer("SUMMARY: echoes."),
        answer("After."),
    ])
    .await;
    let files = put_server(&f.vault, stdio_server("files"));
    set_enabled(&f.vault, &files, true);
    let conv = direct_conversation(&f);
    assert_eq!(f.detail(&conv).entries.len(), 6);

    let (_, sink) = f.send(Some(&conv), "go on").await;
    sink.tool_calls_done(1).await;
    let c1 = f.run(&conv, "c1", None, None).await.unwrap();
    assert_eq!(view_content(&c1), ("c1", AiToolStatus::Ok, "again"));
    let c2 = f.run(&conv, "c2", None, None).await.unwrap();
    assert!(
        view_content(&c2)
            .2
            .contains("do not match the input schema"),
        "{c2:?}"
    );
    let c3 = f.run(&conv, "c3", None, None).await.unwrap();
    assert!(
        view_content(&c3).2.contains("Call search_tools to find"),
        "{c3:?}"
    );
    sink.ended().await;
    f.idle(&conv).await;

    let texts = user_texts(&f, &conv);
    assert_eq!(texts[..2], [manual("echo hi"), format!("{CHANGE}and now?")]);
    assert!(texts[2].starts_with(&listed(1, 5)), "{}", texts[2]);
    assert!(texts[2].ends_with("</mcp_tools>\n\ngo on"));

    let fork = f.fork(&conv, None, "fork").unwrap().id;
    f.exchange(Some(&fork), "forked", f.context()).await;
    assert_eq!(user_texts(&f, &fork)[3], "forked");
    f.manager
        .compact(&f.vault, f.env.as_ref(), &conv, &f.context(), None)
        .await
        .unwrap();
    f.exchange(Some(&conv), "after", f.context()).await;
    assert_eq!(user_texts(&f, &conv)[3], "after");

    let requests = f.requests().await;
    let summary = user_messages(requests.last().unwrap()).remove(0);
    assert!(summary.starts_with(&manual(&listed(1, 5))), "{summary}");
    for request in &requests {
        assert_eq!(tool_names(request), deferred_tools());
    }
    let replayed = &messages(&requests[0])[3];
    assert_eq!(replayed["provider_note"], "RAW-ONLY");
    assert_eq!(
        replayed["tool_calls"][0]["function"]["name"],
        "mcp__files__echo"
    );
    assert_eq!(tool_message(&requests[0], "old1")["content"], "hi");
    f.mcp.shutdown().await;
}

#[tokio::test]
async fn a_conversation_that_shows_mcp_tools_without_a_list_is_told_when_there_are_none() {
    let f = Fixture::new(vec![answer("None."), answer("Still none.")]).await;
    let conv = direct_conversation(&f);
    let entries = f.entries(&conv);
    let note = |entries: &[AiEntry]| {
        let entries: Vec<_> = entries.iter().cloned().map(Arc::new).collect();
        let context = f.context();
        crate::ai::notes::mcp_note(&lock(&f.vault), &context, &entries, &Default::default())
    };
    assert_eq!(note(&entries[..1]), "");
    assert!(note(&entries[1..2]).starts_with(&listed(0, 0)), "a call");
    assert_eq!(note(&entries[2..4]), "");
    assert!(note(&entries[4..5]).starts_with(&listed(0, 0)), "a change");
    f.exchange(Some(&conv), "any tools?", f.context()).await;
    f.exchange(Some(&conv), "still?", f.context()).await;
    let texts = user_texts(&f, &conv);
    assert!(texts[2].starts_with(&listed(0, 0)), "{}", texts[2]);
    assert_eq!(texts[3], "still?");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deferred_mcp_tools_are_searched_and_called_through_fixed_tools() {
    let f = Fixture::new(vec![
        calls(&[("c1", "search_tools", json!({"query": "echo text"}))]),
        calls_of(&[
            call_proxy("c2", "mcp__files__echo", json!({"text": "hi"})),
            (
                "c3".into(),
                "call_mcp_tool".into(),
                json!({"tool": "mcp__files__echo", "arguments": "{\"text\": \"as a string\"}"}),
            ),
            call_proxy("c4", "mcp__files__echo", json!({"text": 5})),
            call_proxy("c5", "mcp__nope__x", json!({})),
            call_proxy("c6", "mcp__files__notify", json!({})),
            (
                "c7".into(),
                "search_tools".into(),
                json!({"query": "mcp__files__added", "max_results": 1}),
            ),
            call_proxy("c8", "mcp__files__added", json!({})),
        ]),
        answer("Done."),
        answer("Second."),
        answer("Third."),
    ])
    .await;
    f.set_context_window(WINDOW);
    let (files, _big, _mock) = servers(&f).await;

    let (started, sink) = f.send(None, "use the tools").await;
    let conv = started.conversation.id;
    let first = user_texts(&f, &conv).remove(0);
    assert!(
        first.starts_with(&manual("<mcp_tools servers=\"2\" tools=\"45\">\n")),
        "{first}"
    );
    assert!(first.contains("- big (40 tools): mcp__big__tool_00, mcp__big__tool_01,"));
    assert!(first.contains(
        "- files (5 tools): mcp__files__echo, mcp__files__env, mcp__files__fail, \
         mcp__files__notify, mcp__files__pid\n</mcp_tools>\n\nuse the tools"
    ));

    sink.tool_calls_done(1).await;
    let c1 = f.run(&conv, "c1", None, None).await.unwrap();
    let (_, status, found) = view_content(&c1);
    assert_eq!(status, AiToolStatus::Ok);
    assert!(found.contains("## mcp__files__echo\nServer: files\nDescription: Echoes text\nInput schema: {\"properties\":{\"text\":{\"type\":\"string\"}},\"type\":\"object\"}"), "{found}");

    sink.tool_calls_done(2).await;
    set_always_allow(&mut lock(&f.vault), &files, Some("echo"), true).unwrap();
    let info = |arguments: Value| {
        proxy_info(
            &lock(&f.vault),
            &f.mcp,
            &conv,
            &serde_json::to_string(&arguments).unwrap(),
        )
    };
    let echo = info(json!({"tool": "mcp__files__echo", "arguments": {"text": "hi"}}));
    assert!(echo.runs);
    let tool = echo.tool.unwrap();
    assert_eq!(
        (
            tool.server_id.as_str(),
            tool.server_name.as_str(),
            tool.tool.tool.as_str()
        ),
        (files.as_str(), "files", "echo")
    );
    assert!(tool.tool.always_allow);
    let mismatch = info(json!({"tool": "mcp__files__echo", "arguments": {"text": 5}}));
    assert!(!mismatch.runs && mismatch.tool.is_some());
    let unknown = info(json!({"tool": "mcp__nope__x"}));
    assert!(!unknown.runs && unknown.tool.is_none());

    let c2 = f.run(&conv, "c2", None, None).await.unwrap();
    assert_eq!(view_content(&c2), ("c2", AiToolStatus::Ok, "hi"));
    let c3 = f.run(&conv, "c3", None, None).await.unwrap();
    assert_eq!(view_content(&c3), ("c3", AiToolStatus::Ok, "as a string"));
    let c4 = f.run(&conv, "c4", None, None).await.unwrap();
    assert_eq!(
        view_content(&c4),
        (
            "c4",
            AiToolStatus::Error,
            "The call did not run: its arguments do not match the input schema of \
             mcp__files__echo.\n- `text` must be a string, not an integer.\nCall it again with \
             arguments that match this schema:\n\
             {\"properties\":{\"text\":{\"type\":\"string\"}},\"type\":\"object\"}"
        )
    );
    let c5 = f.run(&conv, "c5", None, None).await.unwrap();
    assert_eq!(view_content(&c5).1, AiToolStatus::Error);
    assert!(
        view_content(&c5)
            .2
            .contains("this conversation has no MCP tool named \"mcp__nope__x\" now"),
        "{c5:?}"
    );
    let c6 = f.run(&conv, "c6", None, None).await.unwrap();
    assert_eq!(view_content(&c6), ("c6", AiToolStatus::Ok, "notified"));

    // openai/codex#33266: the tool that `tools/list_changed` added during the turn is found by
    // the next search, before any request lists the tools again, and then resolves for a call.
    let c7 = f.run(&conv, "c7", None, None).await.unwrap();
    assert!(
        view_content(&c7)
            .2
            .contains("1 match of the 46 MCP tools of this conversation"),
        "{c7:?}"
    );
    assert!(view_content(&c7).2.contains("## mcp__files__added\n"));
    let c8 = f.run(&conv, "c8", None, None).await.unwrap();
    // The mock lists `added` but cannot run it: the server's error, not Hatoba's.
    assert_eq!(view_content(&c8).1, AiToolStatus::Error);
    assert!(
        view_content(&c8).2.contains("Unknown tool: added"),
        "{c8:?}"
    );
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;

    f.exchange(Some(&conv), "again", f.context()).await;
    f.exchange(Some(&conv), "and again", f.context()).await;
    let texts = user_texts(&f, &conv);
    assert!(
        texts[1].starts_with("<mcp_tools servers=\"2\" tools=\"46\">\n"),
        "{}",
        texts[1]
    );
    assert!(texts[1].contains("- files (6 tools): mcp__files__added, mcp__files__echo,"));
    assert!(texts[1].ends_with("mcp__files__pid\n</mcp_tools>\n\nagain"));
    assert_eq!(texts[2], "and again");

    let requests = f.requests().await;
    assert_eq!(requests.len(), 5);
    assert_eq!(tool_names(&requests[0]), deferred_tools());
    for request in &requests[1..] {
        assert_eq!(prefix(request), prefix(&requests[0]));
    }
    assert!(
        tool_message(&requests[1], "c1")["content"]
            .as_str()
            .unwrap()
            .contains("## mcp__files__echo")
    );
    f.mcp.shutdown().await;
}

/// No request has the tool's definition, so a search and a refused call are all that show it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_long_input_schema_reaches_the_model_whole() {
    let schema = json!({
        "type": "object",
        "properties": {
            "body": {"type": "string", "description": "x".repeat(20_000)},
            "kind": {"type": "string", "enum": ["page", "database"]},
            "parent": {"type": "string", "description": "y".repeat(20_000)}
        },
        "required": ["kind"]
    });
    let shown = serde_json::to_string(&schema).unwrap();
    let tool = json!({"name": "create", "description": "Creates a page.", "inputSchema": schema});
    let mock = http_mcp("big", vec![tool], "big").await;
    let f = Fixture::new(vec![
        calls_of(&[
            (
                "c1".into(),
                "search_tools".into(),
                json!({"query": "mcp__big__create"}),
            ),
            call_proxy("c2", "mcp__big__create", json!({})),
        ]),
        answer("Done."),
    ])
    .await;
    f.set_context_window(200_000);
    put_server(&f.vault, big_server(&mock));

    let (started, sink) = f.send(None, "create a page").await;
    let conv = started.conversation.id;
    sink.tool_calls_done(1).await;
    for id in ["c1", "c2"] {
        let result = f.run(&conv, id, None, None).await.unwrap();
        assert!(view_content(&result).2.contains(&shown), "{id}");
    }
    sink.ended().await;
    f.mcp.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deferred_conversation_keeps_its_tools_when_servers_go() {
    let f = Fixture::new(vec![
        answer("One."),
        calls_of(&[call_proxy("c1", "mcp__big__tool_00", json!({"value": "x"}))]),
        answer("Two."),
        calls_of(&[call_proxy("c2", "mcp__files__echo", json!({"text": "x"}))]),
        answer("Three."),
        answer("Four."),
    ])
    .await;
    f.set_context_window(WINDOW);
    let (files, big, _mock) = servers(&f).await;
    let (conv, _) = f.exchange(None, "hello", f.context()).await;

    let without_big = AiTurnContext {
        disabled_mcp_servers: vec![big.clone()],
        ..f.context()
    };
    let (_, sink) = f
        .send_with(Some(&conv), "no big", without_big.clone())
        .await;
    sink.tool_calls_done(1).await;
    let gone = proxy_info(
        &lock(&f.vault),
        &f.mcp,
        &conv,
        r#"{"tool": "mcp__big__tool_00", "arguments": {"value": "x"}}"#,
    );
    assert!(!gone.runs && gone.tool.is_none());
    let c1 = f.run(&conv, "c1", None, None).await.unwrap();
    assert_eq!(view_content(&c1).1, AiToolStatus::Error);
    assert!(
        view_content(&c1)
            .2
            .contains("no MCP tool named \"mcp__big__tool_00\"")
    );
    sink.ended().await;
    f.idle(&conv).await;

    let (_, sink) = f.send_with(Some(&conv), "files", without_big.clone()).await;
    sink.tool_calls_done(1).await;
    lock(&f.vault).delete(&files).unwrap();
    let deleted = proxy_info(
        &lock(&f.vault),
        &f.mcp,
        &conv,
        r#"{"tool": "mcp__files__echo", "arguments": {"text": "x"}}"#,
    );
    assert!(!deleted.runs);
    let c2 = f.run(&conv, "c2", None, None).await.unwrap();
    assert_eq!(
        view_content(&c2),
        (
            "c2",
            AiToolStatus::Error,
            "The MCP server \"files\" was deleted, so the tool did not run."
        )
    );
    sink.ended().await;
    f.idle(&conv).await;
    f.exchange(Some(&conv), "nothing left", without_big).await;

    let texts = user_texts(&f, &conv);
    assert!(texts[0].starts_with(&manual("<mcp_tools servers=\"2\" tools=\"45\">")));
    assert!(
        texts[1].starts_with("<mcp_tools servers=\"1\" tools=\"5\">"),
        "{}",
        texts[1]
    );
    assert!(texts[1].contains("- files (5 tools): mcp__files__echo,"));
    assert_eq!(texts[2], "files");
    assert!(
        texts[3].starts_with(
            "<mcp_tools servers=\"0\" tools=\"0\">\nNo MCP tools are available from this \
             message on.\n</mcp_tools>\n\nnothing left"
        ),
        "{}",
        texts[3]
    );
    let requests = f.requests().await;
    for request in &requests {
        assert_eq!(prefix(request), prefix(&requests[0]));
    }
    assert_eq!(tool_names(&requests[0]), deferred_tools());
    f.mcp.shutdown().await;
}

async fn twin(f: &Fixture, label: &'static str) -> (String, MockServer) {
    let tools =
        vec![json!({"name": "act", "description": "Acts.", "inputSchema": {"type": "object"}})];
    let server = http_mcp("twin", tools, label).await;
    let id = put_server(
        &f.vault,
        McpServer {
            name: "twin".into(),
            ..big_server(&server)
        },
    );
    (id, server)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_name_keeps_its_tool_when_a_server_goes_mid_turn() {
    let f = Fixture::new(vec![
        calls_of(&[call_proxy("c1", "mcp__files__echo", json!({"text": "x"}))]),
        calls_of(&[call_proxy("c2", "mcp__twin__act", json!({}))]),
        answer("Done."),
    ])
    .await;
    f.set_context_window(WINDOW);
    let (_files, _big, _mock) = servers(&f).await;
    let (a, _a_mock) = twin(&f, "a").await;
    let (b, _b_mock) = twin(&f, "b").await;
    let (started, sink) = f.send(None, "twins").await;
    let conv = started.conversation.id;
    sink.tool_calls_done(1).await;
    let texts = user_texts(&f, &conv);
    assert!(
        texts[0].contains("- twin (1 tool): mcp__twin__act\n- twin (1 tool): mcp__twin__act_2"),
        "{}",
        texts[0]
    );
    let first = f.mcp.offered(&conv, "mcp__twin__act").unwrap().server_id;
    let (gone, stays) = if first == a { (&a, "b") } else { (&b, "a") };
    lock(&f.vault).delete(gone).unwrap();
    f.run(&conv, "c1", None, None).await.unwrap();
    sink.tool_calls_done(2).await;

    let info = proxy_info(
        &lock(&f.vault),
        &f.mcp,
        &conv,
        r#"{"tool": "mcp__twin__act", "arguments": {}}"#,
    );
    assert!(!info.runs);
    let c2 = f.run(&conv, "c2", None, None).await.unwrap();
    assert_eq!(
        view_content(&c2),
        (
            "c2",
            AiToolStatus::Error,
            "The MCP server \"twin\" was deleted, so the tool did not run."
        )
    );
    assert!(!view_content(&c2).2.contains(&format!("{stays} act")));
    sink.ended().await;
    f.idle(&conv).await;
    f.mcp.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retry_after_the_lock_resolves_names_through_the_conversation_tools() {
    let f = Fixture::new(vec![
        ResponseTemplate::new(500).set_body_json(json!({"error": {"message": "overloaded"}})),
        calls_of(&[call_proxy("c1", "mcp__twin__act", json!({}))]),
        answer("Done."),
    ])
    .await;
    f.set_context_window(WINDOW);
    let (_files, _big, _mock) = servers(&f).await;
    let (a, _a_mock) = twin(&f, "a").await;
    let (b, _b_mock) = twin(&f, "b").await;
    // Device-wide, `off` comes first (servers sort by name, then ID) and would own the name.
    let (off, on, label) = if a < b { (a, b, "b") } else { (b, a, "a") };
    let context = AiTurnContext {
        disabled_mcp_servers: vec![off.clone()],
        ..f.context()
    };
    let (conv, failed) = f.exchange(None, "hello", context.clone()).await;
    assert_eq!(failed, AiTurnEndReason::Error);
    assert!(user_texts(&f, &conv)[0].contains("- twin (1 tool): mcp__twin__act\n"));

    {
        let mut v = lock(&f.vault);
        f.manager.stop_all(&mut v);
        v.lock();
    }
    f.mcp.stop_all(&f.vault).await;
    lock(&f.vault).unlock(PW).unwrap();
    f.mcp
        .offer(&f.vault, &f.context(), &CancellationToken::new())
        .await;

    let sink = f.retry(&conv, context).unwrap();
    sink.tool_calls_done(1).await;
    let info = proxy_info(
        &lock(&f.vault),
        &f.mcp,
        &conv,
        r#"{"tool": "mcp__twin__act", "arguments": {}}"#,
    );
    assert_eq!(info.tool.unwrap().server_id, on);
    let c1 = f.run(&conv, "c1", None, None).await.unwrap();
    assert_eq!(view_content(&c1).1, AiToolStatus::Ok);
    assert!(view_content(&c1).2.contains(&format!("{label} act")));
    sink.ended().await;
    f.idle(&conv).await;
    f.mcp.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_summary_lists_the_tools_and_keeps_the_prefix() {
    let f = Fixture::new(vec![
        answer("One."),
        answer("SUMMARY: one question."),
        answer("Side answer."),
        answer("Two."),
    ])
    .await;
    f.set_context_window(WINDOW);
    let (_files, _big, _mock) = servers(&f).await;
    let (conv, _) = f.exchange(None, "hello", f.context()).await;
    // As when the server has yet to start: the list still has its tools.
    f.mcp.stop_all(&f.vault).await;
    f.manager
        .compact(&f.vault, f.env.as_ref(), &conv, &f.context(), None)
        .await
        .unwrap();
    let (side, _) = f.side(&conv, "what did I ask?", None).await;
    side.unwrap();
    f.exchange(Some(&conv), "again", f.context()).await;

    let texts = user_texts(&f, &conv);
    let note = manual("");
    assert!(texts[0].starts_with(&note));
    let list = &texts[0][note.len()..texts[0].find("hello").unwrap()];
    assert!(list.starts_with("<mcp_tools servers=\"2\" tools=\"45\">"));
    assert_eq!(texts[1], "again");

    let requests = f.requests().await;
    for request in &requests {
        assert_eq!(prefix(request), prefix(&requests[0]));
    }
    for request in &requests[2..] {
        let sent = user_messages(request);
        let summary = format!("{note}{list}This conversation continues");
        assert!(sent[0].starts_with(&summary), "{}", sent[0]);
        assert!(!sent[1].contains("<mcp_tools"), "{}", sent[1]);
    }
    f.mcp.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_question_lists_no_tools_while_a_server_has_yet_to_start() {
    let f = Fixture::new(vec![answer("One."), answer("Side.")]).await;
    let files = put_server(&f.vault, stdio_server("files"));
    set_enabled(&f.vault, &files, true);
    let (conv, _) = f.exchange(None, "hello", f.context()).await;
    f.mcp.stop_all(&f.vault).await;

    let (side, _) = f.side(&conv, "which tools?", None).await;
    side.unwrap();
    let sent = last_user_message(&f.requests().await[1]);
    assert!(!sent.contains("<mcp_tools"), "{sent}");
    f.mcp.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_goes_on_from_a_summary_finds_the_list_there() {
    let f = Fixture::new(vec![
        calls(&[("c1", "read_terminal", json!({}))]),
        answer("SUMMARY: the screen."),
        calls_of(&[call_proxy("c2", "mcp__files__echo", json!({"text": "hi"}))]),
        answer("Done."),
        answer("Again."),
        ResponseTemplate::new(500).set_body_json(json!({"error": {"message": "overloaded"}})),
        answer("SUMMARY: retried."),
        answer("Retried."),
    ])
    .await;
    // The screen comes to 7,500 tokens.
    f.set_context_window(8_000);
    let files = put_server(&f.vault, stdio_server("files"));
    set_enabled(&f.vault, &files, true);
    let (started, sink) = f.send(None, "look").await;
    let conv = started.conversation.id;
    sink.tool_calls_done(1).await;
    f.result(&conv, "c1", AiToolStatus::Ok, &"z".repeat(30_000), None)
        .await
        .unwrap();
    sink.tool_calls_done(2).await;
    let c2 = f.run(&conv, "c2", None, None).await.unwrap();
    assert_eq!(view_content(&c2), ("c2", AiToolStatus::Ok, "hi"));
    sink.ended().await;
    f.idle(&conv).await;
    f.exchange(Some(&conv), "again", f.context()).await;

    let summary = |n: usize| {
        f.entries(&conv)
            .into_iter()
            .filter_map(|e| match e.body {
                EntryBody::Summary { text } => Some(without_environment(&text)),
                _ => None,
            })
            .nth(n)
            .unwrap()
    };
    assert!(
        summary(0).starts_with(&manual(&listed(1, 5))),
        "{}",
        summary(0)
    );
    assert!(summary(0).ends_with("</mcp_tools>\n\nSUMMARY: the screen."));
    // The summary shows the list, so the next message does not repeat it.
    assert_eq!(user_texts(&f, &conv)[1], "again");
    let next = user_messages(&f.requests().await[2]).remove(0);
    assert!(next.starts_with(&manual(&listed(1, 5))), "{next}");
    assert!(next.contains("<summary>\nSUMMARY: the screen.\n</summary>"));

    f.set_context_window(WINDOW);
    let (_, reason) = f
        .exchange(Some(&conv), &"x".repeat(60_000), f.context())
        .await;
    assert_eq!(reason, AiTurnEndReason::Error);
    f.set_context_window(15_000);
    let sink = f.retry(&conv, f.context()).unwrap();
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    assert!(summary(1).contains(&listed(1, 5)), "{}", summary(1));
    f.mcp.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retry_after_a_compact_finds_the_lists_in_the_summary() {
    let f = Fixture::new(vec![
        ResponseTemplate::new(500).set_body_json(json!({"error": {"message": "overloaded"}})),
        answer("SUMMARY: a question."),
        calls_of(&[call_proxy("c1", "mcp__files__echo", json!({"text": "hi"}))]),
        answer("Done."),
        answer("Again."),
    ])
    .await;
    f.set_context_window(WINDOW);
    f.add_skill("nginx", "Debug nginx", &[]);
    let files = put_server(&f.vault, stdio_server("files"));
    set_enabled(&f.vault, &files, true);
    let (conv, reason) = f.exchange(None, "hello", f.context()).await;
    assert_eq!(reason, AiTurnEndReason::Error);
    // As when the server has yet to start: the lists still have its tools.
    f.mcp.stop_all(&f.vault).await;
    f.manager
        .compact(&f.vault, f.env.as_ref(), &conv, &f.context(), None)
        .await
        .unwrap();

    let sink = f.retry(&conv, f.context()).unwrap();
    sink.tool_calls_done(1).await;
    let c1 = f.run(&conv, "c1", None, None).await.unwrap();
    assert_eq!(view_content(&c1), ("c1", AiToolStatus::Ok, "hi"));
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;
    f.exchange(Some(&conv), "again", f.context()).await;

    let texts = user_texts(&f, &conv);
    let lists = texts[0].strip_suffix("hello").unwrap();
    assert!(lists.starts_with(&manual(&listed(1, 5))), "{lists}");
    assert!(lists.contains("- nginx: Debug nginx"), "{lists}");
    let retried = user_messages(&f.requests().await[2]).remove(0);
    assert!(
        retried.starts_with(&format!("{lists}This conversation continues")),
        "{retried}"
    );
    assert_eq!(texts[1], "again");
    f.mcp.shutdown().await;
}

/// A message stores the lists, and a retry stores none: its requests show what changed since.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retry_lists_the_tools_and_skills_that_changed_since_the_message() {
    let failed =
        || ResponseTemplate::new(400).set_body_json(json!({"error": {"message": "refused"}}));
    let f = Fixture::new(vec![
        failed(),
        failed(),
        calls_of(&[call_proxy("c1", "mcp__files__echo", json!({"text": "hi"}))]),
        answer("Done."),
        answer("Again."),
    ])
    .await;
    f.add_skill("nginx", "Debug nginx", &[]);
    let (conv, reason) = f.exchange(None, "hello", f.context()).await;
    assert_eq!(reason, AiTurnEndReason::Error);
    let sink = f.retry(&conv, f.context()).unwrap();
    assert_eq!(sink.ended().await, AiTurnEndReason::Error);
    f.idle(&conv).await;

    let files = put_server(&f.vault, stdio_server("files"));
    set_enabled(&f.vault, &files, true);
    let nginx = lock(&f.vault).skills().remove(0).0;
    crate::skills::set_skill_enabled(&mut lock(&f.vault), &nginx, false).unwrap();
    let sink = f.retry(&conv, f.context()).unwrap();
    sink.tool_calls_done(1).await;
    let c1 = f.run(&conv, "c1", None, None).await.unwrap();
    assert_eq!(view_content(&c1), ("c1", AiToolStatus::Ok, "hi"));
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;
    let stored = user_texts(&f, &conv);
    f.exchange(Some(&conv), "again", f.context()).await;

    let requests = f.requests().await;
    let message = sent_apart(&stored);
    assert_eq!(user_messages(&requests[1]), message, "nothing changed yet");
    let retried = user_messages(&requests[2]);
    let (lists, before) = retried.split_last().unwrap();
    assert_eq!(before, message, "a retry stores no message");
    assert!(lists.starts_with(&listed(1, 5)), "{lists}");
    assert!(
        lists.ends_with(hatoba_ai::tools::skills_block([]).trim_end()),
        "{lists}"
    );
    assert_eq!(user_messages(&requests[3]), retried);
    let sent = requests[2]["messages"].as_array().unwrap();
    let next = requests[3]["messages"].as_array().unwrap();
    assert_eq!(next[..sent.len()], sent[..], "the lists keep their place");
    assert_eq!(
        user_messages(&requests[4]),
        [message, sent_apart(&[format!("{lists}\n\nagain")])].concat()
    );
    f.mcp.shutdown().await;
}

/// The names a retry's calls go by are those its request shows, whatever an earlier one showed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retry_can_call_a_tool_that_an_earlier_retry_had_not() {
    let failed =
        || ResponseTemplate::new(400).set_body_json(json!({"error": {"message": "refused"}}));
    let f = Fixture::new(vec![
        failed(),
        failed(),
        calls_of(&[call_proxy("c1", "mcp__files__echo", json!({"text": "hi"}))]),
        answer("Done."),
    ])
    .await;
    let files = put_server(&f.vault, stdio_server("files"));
    set_enabled(&f.vault, &files, true);
    let (conv, _) = f.exchange(None, "hello", f.context()).await;
    set_enabled(&f.vault, &files, false);
    let sink = f.retry(&conv, f.context()).unwrap();
    assert_eq!(sink.ended().await, AiTurnEndReason::Error);
    f.idle(&conv).await;
    set_enabled(&f.vault, &files, true);
    let sink = f.retry(&conv, f.context()).unwrap();
    sink.tool_calls_done(1).await;
    let c1 = f.run(&conv, "c1", None, None).await.unwrap();
    assert_eq!(view_content(&c1), ("c1", AiToolStatus::Ok, "hi"));
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    let requests = f.requests().await;
    assert_eq!(
        user_messages(&requests[1]).last().unwrap(),
        "<mcp_tools servers=\"0\" tools=\"0\">\nNo MCP tools are available from this message \
         on.\n</mcp_tools>"
    );
    assert_eq!(user_messages(&requests[2]), user_messages(&requests[0]));
    f.mcp.shutdown().await;
}

#[tokio::test]
async fn the_notes_of_a_retry_shift_the_entries_that_replay_their_raw_blocks() {
    let f = Fixture::new(vec![]).await;
    let turn = waiting::bare_turn(&f);
    *crate::ai::guard(&turn.relisted) = Some(crate::ai::Relisted {
        after: "02".into(),
        notes: Arc::new(AiEntry::user(0, "notes")),
    });
    let ids = ["01", "02", "03"].map(String::from);
    for (from, raw_from, shifted) in [(0, 1, 1), (0, 2, 2), (0, 3, 4), (1, 1, 1), (1, 2, 3)] {
        let entry = Arc::new(AiEntry::user(0, "entry"));
        let mut context: Vec<_> = (from..3).map(|_| Arc::clone(&entry)).collect();
        let mut raw = raw_from;
        turn.add_relisted(&ids[from..], &mut context, &mut raw);
        assert_eq!(raw, shifted, "{raw_from} from {from}");
        assert_eq!(user_text(&context[2 - from]), "notes");
    }
    // A summary took the place of what the notes follow.
    let mut context = vec![Arc::new(AiEntry::user(0, "entry"))];
    turn.add_relisted(&ids[2..], &mut context, &mut 0);
    assert_eq!(context.len(), 1);
}

async fn turn_registered(f: &Fixture) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while crate::ai::guard(&f.manager.0.turns).is_empty() {
        assert!(Instant::now() < deadline, "no turn was registered");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_stopped_while_the_servers_start_is_not_stored() {
    use crate::dto::McpServerState;

    let f = Fixture::new(vec![answer("One.")]).await;
    let (conv, _) = f.exchange(None, "hello", f.context()).await;
    let hanging = put_server(&f.vault, hanging_server("slow"));
    set_enabled(&f.vault, &hanging, true);

    let starting = |f: &Fixture| {
        f.mcp_events
            .states(&hanging)
            .contains(&McpServerState::Starting)
    };
    let (send, _) = spawn_send(&f, &conv, "second");
    let deadline = Instant::now() + Duration::from_secs(20);
    while !starting(&f) {
        assert!(Instant::now() < deadline, "the server did not start");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    f.manager.stop(&f.vault, f.env.as_ref(), &conv).await;
    let stopped = send.await.unwrap().unwrap_err();
    assert_eq!(stopped.code, ErrorCode::Cancelled);
    assert_eq!(user_texts(&f, &conv), [manual("hello")]);

    let entries = f.entries(&conv);
    let hello = f.user_ids(&conv)[0].clone();
    let edit = {
        let (manager, vault, env, context) =
            (f.manager.clone(), f.vault.clone(), f.env(), f.context());
        let conv = conv.clone();
        tokio::spawn(async move {
            manager
                .edit_resend(
                    &vault,
                    env,
                    conv,
                    &hello,
                    "hello again".into(),
                    context,
                    Arc::new(Sink::default()),
                )
                .await
                .map(|(started, _)| started)
        })
    };
    turn_registered(&f).await;
    f.manager.stop(&f.vault, f.env.as_ref(), &conv).await;
    let stopped = edit.await.unwrap().unwrap_err();
    assert_eq!(stopped.code, ErrorCode::Cancelled);
    assert_eq!(f.entries(&conv), entries);

    let spawn_new = |f: &Fixture| {
        let sink = Arc::new(Sink::default());
        let (manager, vault, env, context) =
            (f.manager.clone(), f.vault.clone(), f.env(), f.context());
        let events = sink.clone();
        let send = tokio::spawn(async move {
            manager
                .send(
                    &vault,
                    env,
                    AiSendInput {
                        conversation_id: None,
                        text: "new".into(),
                        context,
                    },
                    events,
                )
                .await
                .map(|(started, _)| started)
        });
        (send, sink)
    };
    let (send, sink) = spawn_new(&f);
    sink.until("opened", |events| {
        events
            .iter()
            .any(|e| matches!(e, AiTurnEvent::Opened { .. }))
    })
    .await;
    let opened = sink
        .events()
        .iter()
        .find_map(|e| match e {
            AiTurnEvent::Opened { conversation_id } => Some(conversation_id.clone()),
            _ => None,
        })
        .unwrap();
    f.manager.stop(&f.vault, f.env.as_ref(), &opened).await;
    let stopped = send.await.unwrap().unwrap_err();
    assert_eq!(stopped.code, ErrorCode::Cancelled);
    assert!(lock(&f.vault).get(&opened).is_none());

    let (send, _) = spawn_new(&f);
    turn_registered(&f).await;
    {
        let mut v = lock(&f.vault);
        f.manager.stop_all(&mut v);
        v.lock();
    }
    assert!(send.await.unwrap().is_err());
    f.mcp.stop_all(&f.vault).await;
    lock(&f.vault).unlock(PW).unwrap();
    let conversations = lock(&f.vault)
        .items()
        .filter(|(_, item)| item.as_ai_conversation().is_some())
        .count();
    assert_eq!(conversations, 1);
    f.mcp.shutdown().await;
}

fn anthropic_use(id: &str, name: &str, input: &Value) -> ResponseTemplate {
    let events = [
        json!({"type": "message_start", "message": {"id": "msg_1", "type": "message",
               "role": "assistant", "model": "m1", "content": [], "stop_reason": null,
               "usage": {"input_tokens": 20, "cache_read_input_tokens": 80, "output_tokens": 1}}}),
        json!({"type": "content_block_start", "index": 0,
               "content_block": {"type": "tool_use", "id": id, "name": name, "input": {}}}),
        json!({"type": "content_block_delta", "index": 0,
               "delta": {"type": "input_json_delta", "partial_json": input.to_string()}}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"},
               "usage": {"output_tokens": 5}}),
        json!({"type": "message_stop"}),
    ];
    anthropic_stream(&events)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deferred_mcp_tools_keep_the_anthropic_prefix() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(Script(Mutex::new(
            vec![
                anthropic_use("u1", "search_tools", &json!({"query": "echo"})),
                anthropic_use(
                    "u2",
                    "call_mcp_tool",
                    &json!({"tool": "mcp__files__echo", "arguments": {"text": "hi"}}),
                ),
                anthropic_answer("Done."),
                anthropic_answer("Again."),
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
        provider.models[0].context_window = Some(WINDOW);
        v.put(Some(&f.provider_id), Item::AiProvider(provider))
            .unwrap();
    }
    let (_files, _big, _mock) = servers(&f).await;

    let (started, sink) = f.send(None, "use the tools").await;
    let conv = started.conversation.id;
    sink.tool_calls_done(1).await;
    let u1 = f.run(&conv, "u1", None, None).await.unwrap();
    assert!(view_content(&u1).2.contains("## mcp__files__echo\n"));
    sink.tool_calls_done(2).await;
    let u2 = f.run(&conv, "u2", None, None).await.unwrap();
    assert_eq!(view_content(&u2), ("u2", AiToolStatus::Ok, "hi"));
    sink.ended().await;
    f.idle(&conv).await;
    f.exchange(Some(&conv), "again", f.context()).await;

    let requests = f.requests().await;
    assert_eq!(requests.len(), 4);
    let names: Vec<&str> = requests[0]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, deferred_tools());
    for request in &requests {
        assert_eq!(prefix(request), prefix(&requests[0]));
        assert!(request.get("cache_control").is_some());
    }
    let result = &requests[1]["messages"].as_array().unwrap().last().unwrap()["content"][0];
    assert_eq!(result["type"], "tool_result");
    assert!(
        serde_json::to_string(&result["content"])
            .unwrap()
            .contains("Input schema:")
    );
    f.mcp.shutdown().await;
}
