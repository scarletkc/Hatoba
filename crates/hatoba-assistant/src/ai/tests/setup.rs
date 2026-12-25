use hatoba_ai::tools::blocks::{ENVIRONMENT, HOST_NOTES, USER_INSTRUCTIONS, note_block};
use hatoba_ai::tools::{
    Environment, Model, Session, SessionKind, environment_block, host_change_block,
    host_notes_block, model_change_block, terminal_change_block, user_instructions_block,
};

use super::*;

const TAGS: [&str; 3] = [ENVIRONMENT, USER_INSTRUCTIONS, HOST_NOTES];

const MODEL: Model<'static> = Model {
    id: "m1",
    name: "Model 1",
    provider: "Mock",
};

fn environment(host: &str, session: Option<Session<'_>>) -> String {
    environment_block(&Environment {
        date: &chrono::Local::now().format("%Y-%m-%d").to_string(),
        time_zone: iana_time_zone::get_timezone().ok().as_deref(),
        model: MODEL,
        host_name: Some(host),
        host_user: Some("ops"),
        session,
    })
}

fn over_ssh(host: &str, server_id: Option<&str>, connected: bool) -> String {
    let kind = SessionKind::Ssh { server_id };
    environment(host, Some(Session { kind, connected }))
}

fn connected_to(host: &str) -> String {
    over_ssh(host, Some(SERVER_ID), true)
}

/// The messages as they went out, with the notes other tests leave out.
fn sent(body: &Value) -> Vec<&str> {
    messages(body)
        .iter()
        .filter(|m| m["role"] == "user")
        .map(|m| m["content"].as_str().unwrap())
        .collect()
}

/// The newest note of each kind that a request shows.
fn shown(body: &Value) -> [Option<&str>; 3] {
    TAGS.map(|tag| {
        sent(body)
            .into_iter()
            .rev()
            .find_map(|text| note_block(text, tag))
            .map(str::trim_end)
    })
}

impl Fixture {
    fn on_host(&self, host: &str) -> AiTurnContext {
        AiTurnContext {
            host_id: Some(host.to_owned()),
            session_id: Some(LIVE_SESSION.into()),
            ..self.context()
        }
    }

    fn raw_user_texts(&self, conversation_id: &str) -> Vec<String> {
        self.entries(conversation_id)
            .into_iter()
            .filter_map(|e| match e.body {
                EntryBody::User { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    }

    fn set_host_notes(&self, host: &str, notes: &str) {
        let mut v = lock(&self.vault);
        let mut item = v.get(host).and_then(Item::as_host).cloned().unwrap();
        item.ai_notes = notes.into();
        v.put(Some(host), Item::Host(item)).unwrap();
    }

    /// As 0.9.2 stored it: the system prompt told the model the rest.
    fn old_conversation(&self, host: &str, last: Option<&str>) -> String {
        let mut entries = vec![
            AiEntry::user(1, manual("uptime?")),
            self.response("3 days.", &[]),
        ];
        entries.extend(last.map(|text| AiEntry::user(3, text)));
        let item = AiConversation {
            host_id: Some(host.to_owned()),
            ..AiConversation::default()
        };
        self.conversation_of(item, &entries).0
    }
}

#[tokio::test]
async fn a_first_message_ends_its_notes_with_the_environment_the_instructions_and_the_host_notes() {
    let f = Fixture::new(vec![answer("One.")]).await;
    let host = f.add_host("prod-db", "Ask before <restarting> it.");
    f.set_instructions("Answer in English.");
    f.add_skill("nginx", "Debug nginx", &[]);
    let (conv, _) = f.exchange(None, "status?", f.on_host(&host)).await;
    let skills = hatoba_ai::tools::skills_block([("nginx", "Debug nginx")]);
    let text = manual(&format!(
        "{skills}{}<user_instructions>\nAnswer in English.\n</user_instructions>\n\n\
         <host_notes host=\"prod-db\">\nAsk before <restarting> it.\n</host_notes>\n\nstatus?",
        connected_to("prod-db")
    ));
    assert_eq!(f.raw_user_texts(&conv), [text.as_str()]);
    // Nobody typed them, and the panel does not show them.
    assert_eq!(crate::ai::judge::typed_text(&text), "status?");
    for hidden in ["Today's date", "Answer in English", "restarting"] {
        let hits = crate::ai::search(&f.vault, hidden).unwrap();
        assert!(hits.is_empty(), "{hits:?}");
    }
    let system = system_of(&f.requests().await[0]);
    for told in [
        "Model 1",
        "prod-db",
        SERVER_ID,
        "Answer in English.",
        "restarting>",
    ] {
        assert!(!system.contains(told), "{told:?} in {system}");
    }
}

/// The prompt cache and Claude's signed thinking hold only while nothing before the new message
/// changes.
#[tokio::test]
async fn what_changes_in_a_conversation_only_adds_the_note_that_says_so() {
    let f = Fixture::new((0..9).map(|i| answer(&format!("Answer {i}."))).collect()).await;
    let db = f.add_host("prod-db", "PostgreSQL 16.");
    let web = f.add_host("web-1", "");
    f.set_instructions("Answer in English.");
    let on_db = f.on_host(&db);
    let off = |context: &AiTurnContext| AiTurnContext {
        session_id: None,
        ..context.clone()
    };

    let (today, _) = f.exchange(None, "first", on_db.clone()).await;
    let date = chrono::Local::now().format("%Y-%m-%d").to_string();
    let yesterday = f.raw_user_texts(&today)[0].replace(&date, "2020-01-01");
    let item = super::super::find_conversation(&lock(&f.vault), &today).unwrap();
    let entries = [AiEntry::user(1, &yesterday), f.response("Answer.", &[])];
    let (conv, _) = f.conversation_of(item, &entries);

    f.exchange(Some(&conv), "a new day", on_db.clone()).await;
    f.exchange(Some(&conv), "disconnected", off(&on_db)).await;
    f.exchange(Some(&conv), "still so", off(&on_db)).await;
    f.exchange(Some(&conv), "reconnected", on_db.clone()).await;
    f.set_instructions("Be brief.");
    f.exchange(Some(&conv), "new instructions", on_db.clone())
        .await;
    f.set_host_notes(&db, "PostgreSQL 17.");
    f.exchange(Some(&conv), "new notes", on_db).await;
    f.set_instructions("");
    f.exchange(Some(&conv), "moved, no instructions", f.on_host(&web))
        .await;
    f.exchange(Some(&conv), "nothing new", f.on_host(&web))
        .await;

    let dropped = format!(
        "{}{}",
        terminal_change_block(false),
        over_ssh("prod-db", None, false)
    );
    let back = format!("{}{}", terminal_change_block(true), connected_to("prod-db"));
    let moved = [
        host_change_block("prod-db", "web-1"),
        connected_to("web-1"),
        user_instructions_block(""),
        host_notes_block(None, ""),
    ]
    .concat();
    assert_eq!(
        f.raw_user_texts(&conv),
        [
            yesterday,
            format!("{}a new day", connected_to("prod-db")),
            format!("{dropped}disconnected"),
            "still so".to_owned(),
            format!("{back}reconnected"),
            format!("{}new instructions", user_instructions_block("Be brief.")),
            format!(
                "{}new notes",
                host_notes_block(Some("prod-db"), "PostgreSQL 17.")
            ),
            format!("{moved}moved, no instructions"),
            "nothing new".to_owned(),
        ]
    );

    let requests = f.requests().await;
    for pair in requests[1..].windows(2) {
        assert_eq!(without_messages(&pair[0]), without_messages(&pair[1]));
        let before = messages(&pair[0]);
        assert_eq!(before[..], messages(&pair[1])[..before.len()]);
    }
    assert!(tool_names(&requests[2]).contains(&"run_command".to_owned()));
}

/// Newer Claude models refuse the signed thinking of a conversation whose system prompt or tools
/// changed, also after a switch to one that can read it.
#[tokio::test]
async fn a_model_switch_only_adds_the_notes_that_say_so() {
    let f = Fixture::new((0..3).map(|i| answer(&format!("Answer {i}."))).collect()).await;
    f.add_model("m2", "Model 2");
    let to = |model: &str| AiTurnContext {
        model_id: model.into(),
        ..f.context()
    };
    let (conv, _) = f.exchange(None, "one", to("m1")).await;
    f.exchange(Some(&conv), "two", to("m2")).await;
    f.exchange(Some(&conv), "three", to("m2")).await;

    let requests = f.requests().await;
    let told = |i: usize| shown(&requests[i])[0].unwrap();
    assert!(told(0).contains("You are the model \"Model 1\" (m1)"));
    let switched = [
        model_change_block("Model 1 (m1)", "Model 2 (m2)"),
        told(0).replace("\"Model 1\" (m1)", "\"Model 2\" (m2)"),
    ];
    assert_eq!(
        f.raw_user_texts(&conv)[1..],
        [format!("{}\n\ntwo", switched.concat()), "three".to_owned()]
    );
    for pair in requests.windows(2) {
        assert_eq!(system_of(&pair[0]), system_of(&pair[1]));
        assert_eq!(pair[0]["tools"], pair[1]["tools"]);
        let before = messages(&pair[0]);
        assert_eq!(before[..], messages(&pair[1])[..before.len()]);
    }
}

/// So a conversation that moves between them keeps the prompt cache and Claude's signed thinking.
#[tokio::test]
async fn every_place_gets_the_same_system_prompt_and_tools() {
    use crate::dto::{AiDeviceLink, LocalShellKind};

    let f = Fixture::new((0..10).map(|_| answer("Hi.")).collect()).await;
    let host = f.add_host("prod-db", "PostgreSQL 16.");
    let switch = f.add_host("core-sw", "");
    let ssh = f.on_host(&host);
    let device = |link| AiTurnContext {
        device: Some(link),
        ..f.on_host(&switch)
    };
    let places = [
        (ssh.clone(), "open over SSH to the host \"prod-db\""),
        (
            AiTurnContext {
                session_id: None,
                ..ssh.clone()
            },
            "it is not connected now",
        ),
        (
            AiTurnContext {
                tab: false,
                session_id: None,
                ..ssh.clone()
            },
            "No session is open",
        ),
        (
            device(AiDeviceLink::Telnet),
            "open over Telnet to the host \"core-sw\"",
        ),
        (
            device(AiDeviceLink::Serial),
            "open over a serial port to the host \"core-sw\"",
        ),
        (f.local("pc", "zsh", LocalShellKind::Unix), "which runs zsh"),
        (
            f.local("pc", "Ubuntu", LocalShellKind::Wsl),
            "Ubuntu is a WSL distribution",
        ),
        (
            f.local("pc", "PowerShell", LocalShellKind::Powershell),
            "take Windows paths",
        ),
        (
            f.local("pc", "Command Prompt", LocalShellKind::Cmd),
            "take Windows paths",
        ),
        (ssh, "open over SSH to the host \"prod-db\""),
    ];
    let mut conv: Option<String> = None;
    for (context, _) in &places {
        let (id, _) = f.exchange(conv.as_deref(), "hello", context.clone()).await;
        conv = Some(id);
    }
    let requests = f.requests().await;
    assert_eq!(requests.len(), places.len());
    for (request, (_, says)) in requests.iter().zip(&places) {
        assert_eq!(without_messages(request), without_messages(&requests[0]));
        assert_eq!(system_of(request), system_of(&requests[0]));
        let note = shown(request)[0].unwrap();
        assert!(note.contains(says), "{says:?} in {note}");
    }
    for tool in [
        "read_terminal",
        "run_command",
        "send_input",
        "read_file",
        "edit_file",
        "write_file",
        "grep",
        "glob",
    ] {
        assert!(tool_names(&requests[0]).contains(&tool.to_owned()));
    }
    for pair in requests.windows(2) {
        let before = messages(&pair[0]);
        assert_eq!(before[..], messages(&pair[1])[..before.len()]);
    }
}

/// Conversations of 0.9.2 and older show none of the notes, which does not mean that the model
/// knows what they say.
#[tokio::test]
async fn every_request_of_an_old_conversation_tells_what_its_messages_do_not() {
    let f = Fixture::new(vec![
        answer("Message."),
        answer("Retry."),
        answer("Side."),
        calls(&[("x", "read_terminal", json!({}))]),
        answer("SUMMARY"),
        answer("After."),
    ])
    .await;
    let host = f.add_host("prod-db", "PostgreSQL 16.");
    f.set_instructions("Answer in English.");
    let context = f.on_host(&host);
    let notes = [
        connected_to("prod-db"),
        user_instructions_block("Answer in English."),
        host_notes_block(Some("prod-db"), "PostgreSQL 16."),
    ];

    let conv = f.old_conversation(&host, None);
    f.exchange(Some(&conv), "message", context.clone()).await;
    assert_eq!(
        f.raw_user_texts(&conv)[1],
        format!("{}message", notes.concat())
    );

    let conv = f.old_conversation(&host, Some("no answer yet"));
    let stored = f.raw_user_texts(&conv);
    let sink = f.retry(&conv, context.clone()).unwrap();
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;
    assert_eq!(f.raw_user_texts(&conv), stored, "a retry stores no message");

    let conv = f.old_conversation(&host, None);
    let input = AiSideQuestionInput {
        context: context.clone(),
        ..side_input(&f, &conv, 0, "why?", None)
    };
    f.manager
        .side_question(&f.vault, f.env.as_ref(), input, &|_: AiSideEvent| {})
        .await
        .unwrap();

    // The first answer calls a tool, so the fallback without tools goes too.
    let summary = f
        .manager
        .compact(&f.vault, f.env.as_ref(), &conv, &context, None, &|_| {})
        .await
        .unwrap();
    let AiEntryView::Summary { text, .. } = &summary else {
        panic!("expected a summary, got {summary:?}");
    };
    assert_eq!(text, &manual(&format!("{}SUMMARY", notes.concat())));
    f.exchange(Some(&conv), "next", context).await;
    assert_eq!(f.raw_user_texts(&conv).last().unwrap(), "next");

    let requests = f.requests().await;
    assert_eq!(requests.len(), 6);
    assert_eq!(tool_names(&requests[4]), Vec::<String>::new());
    let expected = [0, 1, 2].map(|i| Some(notes[i].trim_end()));
    for (i, request) in requests.iter().enumerate() {
        assert_eq!(shown(request), expected, "request {i}");
    }
}

#[tokio::test]
async fn a_suggestion_tells_what_changed_since_the_reply() {
    let f = Fixture::new(vec![
        answer("3 days."),
        answer("<suggestion>and the load?</suggestion>"),
    ])
    .await;
    let host = f.add_host("prod-db", "");
    let (conv, _) = f.exchange(None, "uptime?", f.on_host(&host)).await;
    f.set_instructions("Be brief.");
    let reply = f
        .detail(&conv)
        .entries
        .last()
        .map(entry_id)
        .unwrap()
        .to_owned();
    f.manager
        .suggest_message(&f.vault, f.env.as_ref(), &conv, &reply, &f.on_host(&host))
        .await
        .unwrap();
    let requests = f.requests().await;
    assert_eq!(
        last_sent(&requests[1]),
        format!(
            "{}{SUGGEST_INSTRUCTION}",
            user_instructions_block("Be brief.")
        )
    );
}

#[tokio::test]
async fn a_retry_after_a_reconnect_says_that_the_session_is_back() {
    let refused =
        ResponseTemplate::new(400).set_body_json(json!({"error": {"message": "refused"}}));
    let f = Fixture::new(vec![refused, answer("Done."), answer("Again.")]).await;
    let host = f.add_host("prod-db", "");
    let off = AiTurnContext {
        session_id: None,
        ..f.on_host(&host)
    };
    let (conv, reason) = f.exchange(None, "status?", off).await;
    assert_eq!(reason, AiTurnEndReason::Error);
    let sink = f.retry(&conv, f.on_host(&host)).unwrap();
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;
    f.exchange(Some(&conv), "again", f.on_host(&host)).await;

    let requests = f.requests().await;
    let back = connected_to("prod-db");
    assert_eq!(sent(&requests[1])[1..], ["status?", back.trim_end()]);
    assert_eq!(
        without_messages(&requests[0]),
        without_messages(&requests[1])
    );
    assert_eq!(system_of(&requests[0]), system_of(&requests[1]));
    assert_eq!(f.raw_user_texts(&conv)[1], format!("{back}again"));
}

#[tokio::test]
async fn a_compact_request_leaves_out_notes_that_do_not_fit() {
    for (window, sent_along) in [(200_000, true), (4_000, false)] {
        let f = Fixture::new(vec![answer("One."), answer("SUMMARY")]).await;
        let host = f.add_host("prod-db", "");
        let (conv, _) = f.exchange(None, "first", f.on_host(&host)).await;
        f.set_context_window(window);
        let instructions = "Be brief. ".repeat(2_000);
        f.set_instructions(&instructions);
        f.manager
            .compact(
                &f.vault,
                f.env.as_ref(),
                &conv,
                &f.on_host(&host),
                None,
                &|_| {},
            )
            .await
            .unwrap();
        let note = user_instructions_block(&instructions);
        let requests = f.requests().await;
        assert_eq!(
            shown(&requests[1])[1],
            sent_along.then_some(note.trim_end()),
            "window {window}"
        );
        assert!(
            last_sent(&requests[1]).ends_with(COMPACT_INSTRUCTION),
            "window {window}"
        );
        let EntryBody::Summary { text } = &f.entries(&conv).last().unwrap().body.clone() else {
            panic!("no summary");
        };
        assert!(text.contains(&note), "window {window}");
    }
}

#[tokio::test]
async fn a_summary_does_not_say_that_there_are_no_instructions() {
    let f = Fixture::new(vec![answer("One."), answer("Two."), answer("SUMMARY")]).await;
    let host = f.add_host("prod-db", "");
    f.set_instructions("Be brief.");
    let (conv, _) = f.exchange(None, "first", f.on_host(&host)).await;
    f.set_instructions("");
    f.exchange(Some(&conv), "second", f.on_host(&host)).await;
    assert!(f.raw_user_texts(&conv)[1].starts_with(&user_instructions_block("")));
    f.manager
        .compact(
            &f.vault,
            f.env.as_ref(),
            &conv,
            &f.on_host(&host),
            None,
            &|_| {},
        )
        .await
        .unwrap();
    let EntryBody::Summary { text } = &f.entries(&conv).last().unwrap().body.clone() else {
        panic!("no summary");
    };
    assert_eq!(
        text,
        &manual(&format!("{}SUMMARY", connected_to("prod-db")))
    );
}
