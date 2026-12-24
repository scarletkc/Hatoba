use super::*;
use hatoba_ai::tools::skills_block;

fn listed(skills: &[(&str, &str)]) -> String {
    skills_block(skills.iter().copied())
}

fn hatoba() -> String {
    hatoba_ai::skills::builtin_description()
}

#[tokio::test]
async fn the_skills_are_listed_in_messages_and_the_prompt_and_tools_stay_as_they_were() {
    let f = Fixture::new((0..6).map(|i| answer(&format!("Answer {i}."))).collect()).await;
    let (conv, _) = f.exchange(None, "none yet", f.context()).await;
    f.set_builtin_skill(true);
    f.add_skill(
        "nginx",
        "Debug nginx",
        &[("SKILL.md", "Run nginx -t first.")],
    );
    f.exchange(Some(&conv), "two now", f.context()).await;
    f.exchange(Some(&conv), "same", f.context()).await;
    f.set_builtin_skill(false);
    let (side, _) = f.side(&conv, "which skills?", None).await;
    side.unwrap();
    f.exchange(Some(&conv), "one left", f.context()).await;
    let nginx = lock(&f.vault).skills().remove(0).0;
    crate::skills::set_skill_enabled(&mut lock(&f.vault), &nginx, false).unwrap();
    f.exchange(Some(&conv), "none left", f.context()).await;

    let description = hatoba();
    let both = listed(&[("hatoba", &description), ("nginx", "Debug nginx")]);
    let one = listed(&[("nginx", "Debug nginx")]);
    let texts = [
        manual("none yet"),
        format!("{both}two now"),
        "same".to_owned(),
        format!("{one}one left"),
        format!("{}none left", listed(&[])),
    ];
    assert_eq!(f.user_texts(&conv), texts);

    let requests = f.requests().await;
    let system = system_of(&requests[0]);
    assert!(system.contains("the newest <skills> note"), "{system}");
    for request in &requests {
        assert_eq!(system_of(request), system);
        assert_eq!(request["tools"], requests[0]["tools"]);
        assert!(tool_names(request).contains(&"read_skill".to_owned()));
    }
    assert_eq!(user_messages(requests.last().unwrap()), sent_apart(&texts));
    let side = last_user_message(&requests[3]);
    assert!(side.starts_with(&one), "{side}");
}

#[tokio::test]
async fn a_first_message_lists_the_skills_and_so_does_a_summary() {
    let f = Fixture::new(vec![answer("One."), answer("SUMMARY."), answer("Two.")]).await;
    f.add_skill("nginx", "Debug nginx", &[]);
    let (conv, _) = f.exchange(None, "hello", f.context()).await;
    f.manager
        .compact(&f.vault, f.env.as_ref(), &conv, &f.context(), None, &|_| {})
        .await
        .unwrap();
    f.exchange(Some(&conv), "again", f.context()).await;
    let list = listed(&[("nginx", "Debug nginx")]);
    assert_eq!(
        f.user_texts(&conv),
        [manual(&format!("{list}hello")), "again".to_owned()]
    );
    let summary = manual(&format!("{list}SUMMARY."));
    assert!(
        f.entries(&conv)
            .iter()
            .any(|e| matches!(&e.body, EntryBody::Summary { text } if *text == summary))
    );
}

#[tokio::test]
async fn a_turn_that_goes_on_from_a_summary_finds_the_skills_there() {
    let f = Fixture::new(vec![
        calls(&[("c1", "read_terminal", json!({}))]),
        answer("SUMMARY: the screen."),
        answer("Done."),
        answer("Again."),
    ])
    .await;
    // The screen comes to 7,500 tokens.
    f.set_context_window(8_000);
    f.add_skill("nginx", "Debug nginx", &[]);
    let (started, sink) = f.send(None, "look").await;
    let conv = started.conversation.id;
    sink.done_with(AiFinish::ToolCalls).await;
    f.result(&conv, "c1", AiToolStatus::Ok, &"z".repeat(30_000), None)
        .await
        .unwrap();
    sink.ended().await;
    f.idle(&conv).await;
    f.exchange(Some(&conv), "again", f.context()).await;

    let list = listed(&[("nginx", "Debug nginx")]);
    let next = user_messages(&f.requests().await[2]).remove(0);
    assert!(
        next.starts_with(&manual(&format!("{list}This conversation continues"))),
        "{next}"
    );
    assert_eq!(f.user_texts(&conv)[1], "again");
}

#[test]
fn skills_saved_in_settings_are_listed_and_read_by_read_skill() {
    use crate::dto::{SkillFileView, SkillInput};
    use hatoba_ai::tools::ReadSkillArgs;

    let f = Fixture::with_base_url(None, "http://127.0.0.1:9/v1".into());
    f.set_builtin_skill(true);
    let mut v = lock(&f.vault);
    let skill = |name: &str, enabled: bool| SkillInput {
        id: None,
        name: name.into(),
        description: format!("About {name}"),
        enabled,
        body: format!("Body of {name}"),
        files: vec![SkillFileView {
            path: "references/tls.md".into(),
            content: format!("TLS of {name}"),
        }],
    };
    crate::skills::save_skill(&mut v, &skill("nginx", true)).unwrap();
    crate::skills::save_skill(&mut v, &skill("apache", false)).unwrap();

    let read = |v: &Vault, name: &str, path: Option<&str>| match crate::ai::skills::read_skill(
        v,
        &ReadSkillArgs {
            name: name.into(),
            path: path.map(str::to_owned),
        },
        VERSION,
    ) {
        crate::ai::job::Job::Ready(status, content) => (status, content),
        _ => panic!("read_skill reads the vault"),
    };
    assert_eq!(
        read(&v, "nginx", None),
        (ToolStatus::Ok, "Body of nginx".into())
    );
    assert_eq!(
        read(&v, "nginx", Some("./references\\tls.md")),
        (ToolStatus::Ok, "TLS of nginx".into())
    );
    assert_eq!(read(&v, "apache", None).0, ToolStatus::Error);

    v.put(
        None,
        Item::Skill(Skill {
            name: "hatoba".into(),
            description: "Legacy notes".into(),
            enabled: true,
            ..Skill::default()
        }),
    )
    .unwrap();
    let builtin = hatoba_ai::skills::builtin_skill(VERSION);
    let note = |v: &Vault| crate::ai::notes::skills_note(v, &[]);
    assert_eq!(
        note(&v),
        listed(&[("hatoba", &builtin.description), ("nginx", "About nginx")])
    );
    let (status, body) = read(&v, "hatoba", None);
    assert_eq!(
        (status, body.as_str()),
        (ToolStatus::Ok, builtin.body.as_str())
    );
    assert!(body.contains(VERSION));
    let file = &builtin.files[0];
    assert_eq!(
        read(&v, "hatoba", Some(&file.path)),
        (ToolStatus::Ok, file.content.clone())
    );
    let (status, missing) = read(&v, "hatoba", Some("nope.md"));
    assert_eq!(status, ToolStatus::Error);
    assert!(missing.contains("references/"), "{missing}");

    let mut settings = v.settings();
    settings.ai.builtin_skill_enabled = false;
    v.put(Some(SETTINGS_ID), Item::Settings(settings)).unwrap();
    assert_eq!(note(&v), listed(&[("nginx", "About nginx")]));
    let (status, refused) = read(&v, "hatoba", None);
    assert_eq!(status, ToolStatus::Error);
    assert!(refused.contains("Enabled skills: nginx."), "{refused}");
}

#[tokio::test]
async fn skill_commands_are_the_enabled_skills_and_run_with_their_skill_md() {
    use crate::ai::{skill_commands, skill_text};
    let f = Fixture::new(Vec::new()).await;
    f.set_builtin_skill(true);
    f.add_skill(
        "nginx",
        "Debug nginx",
        &[
            ("SKILL.md", "Run nginx -t first."),
            ("references/tls.md", "TLS"),
        ],
    );
    let v = lock(&f.vault);
    let names: Vec<String> = skill_commands(&v).into_iter().map(|c| c.name).collect();
    assert_eq!(names, ["hatoba", "nginx"]);
    assert_eq!(
        skill_text(&v, "nginx", VERSION).unwrap(),
        "Run nginx -t first."
    );
    assert!(skill_text(&v, "hatoba", VERSION).unwrap().contains(VERSION));
    assert_eq!(
        skill_text(&v, "apache", VERSION).unwrap_err().code,
        ErrorCode::NotFound
    );
}
