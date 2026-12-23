use super::*;

fn a_change(path: &str, tool: &str) -> crate::ai::files::Change {
    let created = tool == "write_file";
    crate::ai::files::Change {
        meta: crate::ai::files::ChangeMeta {
            server: "ops@db:22".into(),
            path: path.into(),
            tool: tool.into(),
            created,
            mode: None,
        },
        content: crate::ai::files::ChangeContent {
            before: (!created).then(|| "old\n".to_owned()),
            after: "new\n".into(),
        },
    }
}

fn keeper<'a>(
    f: &'a Fixture,
    conv: &'a str,
    response_id: &'a str,
    call: &'a str,
) -> crate::ai::changes::KeepSnapshot<'a> {
    crate::ai::changes::KeepSnapshot::new(&f.vault, revert_key(conv, response_id, call))
}

fn keep_a_change(f: &Fixture, conv: &str, response_id: &str, call: &str, path: &str, tool: &str) {
    use crate::ai::files::Keep as _;
    let keep = keeper(f, conv, response_id, call);
    keep.keep(&a_change(path, tool)).unwrap();
    keep.ended(Some(path));
}

fn revert_key<'a>(
    conv: &'a str,
    response_id: &'a str,
    call: &'a str,
) -> hatoba_core::SnapshotKey<'a> {
    hatoba_core::SnapshotKey {
        conversation_id: conv,
        response_id,
        tool_call_id: call,
    }
}

#[tokio::test]
async fn reverted_file_changes_are_noted_once_on_the_next_message() {
    let f = Fixture::new(vec![
        calls(&[
            (
                "e1",
                "edit_file",
                json!({"path": "app.conf", "old_string": "old", "new_string": "new"}),
            ),
            (
                "w1",
                "write_file",
                json!({"path": "/srv/new.conf", "content": "new\n"}),
            ),
        ]),
        answer("Changed both."),
        answer("You reverted both."),
        answer("Noted."),
        answer("Fine."),
        answer("Noted again."),
    ])
    .await;
    let (started, sink) = f.send(None, "change them").await;
    let conv = started.conversation.id;
    sink.done_with(AiFinish::ToolCalls).await;
    let response = f
        .detail(&conv)
        .entries
        .iter()
        .find(|e| matches!(e, AiEntryView::Assistant { .. }))
        .map(|e| entry_id(e).to_owned())
        .unwrap();
    keep_a_change(&f, &conv, &response, "w1", "/srv/new.conf", "write_file");
    keep_a_change(
        &f,
        &conv,
        &response,
        "e1",
        "/home/ops/app.conf",
        "edit_file",
    );
    let revert = |call: &'static str| {
        let response = response.clone();
        let conv = conv.clone();
        let f = &f;
        async move {
            f.manager
                .file_revert(
                    &f.vault,
                    f.env.as_ref(),
                    revert_key(&conv, &response, call),
                    Some("tab-1"),
                    false,
                )
                .await
        }
    };

    assert_eq!(
        revert("e1").await.unwrap_err().code,
        ErrorCode::InvalidInput
    );
    f.result(&conv, "e1", AiToolStatus::Ok, "Edited app.conf", None)
        .await
        .unwrap();
    f.result(&conv, "w1", AiToolStatus::Ok, "Created /srv/new.conf", None)
        .await
        .unwrap();
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;

    let listed = |f: &Fixture| {
        f.detail(&conv)
            .file_changes
            .into_iter()
            .map(|c| (c.tool_call_id, c.path, c.created, c.state))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        listed(&f),
        [
            (
                "w1".into(),
                "/srv/new.conf".into(),
                true,
                AiFileChangeState::Written
            ),
            (
                "e1".into(),
                "/home/ops/app.conf".into(),
                false,
                AiFileChangeState::Written
            ),
        ]
    );
    assert_eq!(f.manager.file_changes(&f.vault, &conv).unwrap().len(), 2);
    assert_eq!(
        revert("e1").await.unwrap(),
        AiFileRevert::Failed {
            reason: AiRevertFailure::Disconnected,
            detail: None
        }
    );
    assert_eq!(revert("nope").await.unwrap_err().code, ErrorCode::NotFound);
    assert_eq!(listed(&f)[1].3, AiFileChangeState::Written);

    for call in ["e1", "w1"] {
        assert!(
            lock(&f.vault)
                .ai_mark_file_reverted(&revert_key(&conv, &response, call))
                .unwrap()
        );
    }
    assert!(
        listed(&f)
            .iter()
            .all(|c| c.3 == AiFileChangeState::Reverted)
    );
    assert_eq!(
        revert("e1").await.unwrap_err().code,
        ErrorCode::InvalidInput
    );

    let notes = format!(
        "{}{}",
        hatoba_ai::tools::file_revert_block("/home/ops/app.conf", "e1", "edit_file", false),
        hatoba_ai::tools::file_revert_block("/srv/new.conf", "w1", "write_file", true),
    );
    let (answer, _) = f.side(&conv, "what did I undo?", None).await;
    assert_eq!(answer.unwrap().text, "You reverted both.");
    assert_eq!(
        last_user_message(&f.requests().await[2]),
        format!("{notes}{}", side_message("what did I undo?"))
    );
    let (second, sink) = f.send(Some(&conv), "why did you change them?").await;
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;
    let requests = f.requests().await;
    assert_eq!(
        last_user_message(&requests[3]),
        format!("{notes}why did you change them?")
    );
    assert_eq!(
        crate::ai::entries::title_of(&format!("{notes}typed")),
        "typed"
    );
    assert_eq!(
        crate::ai::notes::noted_reverts(&format!("{notes}typed")),
        ["e1", "w1"]
    );

    let (_, sink) = f.send(Some(&conv), "ok").await;
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;
    assert_eq!(last_user_message(&f.requests().await[4]), "ok");

    let (_, sink) = f
        .edit(&conv, entry_id(&second.user_entry), "why?")
        .await
        .unwrap();
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    assert_eq!(
        last_user_message(&f.requests().await[5]),
        format!("{notes}why?")
    );
}

#[tokio::test]
async fn an_edit_before_a_call_deletes_its_snapshot() {
    let f = Fixture::new(vec![
        calls(&[
            (
                "e1",
                "edit_file",
                json!({"path": "app.conf", "old_string": "old", "new_string": "new"}),
            ),
            (
                "w1",
                "write_file",
                json!({"path": "/srv/new.conf", "content": "new\n"}),
            ),
        ]),
        answer("Edited."),
        answer("Fresh start."),
    ])
    .await;
    let (started, sink) = f.send(None, "edit it").await;
    let conv = started.conversation.id;
    sink.done_with(AiFinish::ToolCalls).await;
    let response = f
        .detail(&conv)
        .entries
        .iter()
        .find(|e| matches!(e, AiEntryView::Assistant { .. }))
        .map(|e| entry_id(e).to_owned())
        .unwrap();
    keep_a_change(
        &f,
        &conv,
        &response,
        "e1",
        "/home/ops/app.conf",
        "edit_file",
    );
    keep_a_change(&f, &conv, &response, "w1", "/srv/new.conf", "write_file");
    f.result(&conv, "e1", AiToolStatus::Ok, "Edited", None)
        .await
        .unwrap();
    f.result(&conv, "w1", AiToolStatus::Ok, "Created", None)
        .await
        .unwrap();
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;
    let listed = f.detail(&conv).file_changes;
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().all(|c| c.server == "ops@db:22"));
    assert!(
        lock(&f.vault)
            .ai_mark_file_reverted(&revert_key(&conv, &response, "w1"))
            .unwrap()
    );

    let (_, sink) = f
        .edit(&conv, entry_id(&started.user_entry), "never mind")
        .await
        .unwrap();
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    assert!(f.detail(&conv).file_changes.is_empty());
    let requests = f.requests().await;
    assert_eq!(
        last_user_message(requests.last().unwrap()),
        manual("never mind")
    );
}

#[tokio::test]
async fn writes_keep_their_snapshot_before_they_begin() {
    use crate::ai::files::Keep as _;
    let f = Fixture::new(vec![
        calls(&[
            (
                "w1",
                "write_file",
                json!({"path": "new.conf", "content": "x"}),
            ),
            (
                "w2",
                "write_file",
                json!({"path": "/srv/a", "content": "x"}),
            ),
            (
                "w3",
                "write_file",
                json!({"path": "/srv/b", "content": "x"}),
            ),
            ("e1", "edit_file", json!({"path": "/srv/b"})),
        ]),
        answer("Done."),
    ])
    .await;
    let (started, sink) = f.send(None, "write them").await;
    let conv = started.conversation.id;
    sink.done_with(AiFinish::ToolCalls).await;
    let response = f
        .detail(&conv)
        .entries
        .iter()
        .find(|e| matches!(e, AiEntryView::Assistant { .. }))
        .map(|e| entry_id(e).to_owned())
        .unwrap();
    let states = |f: &Fixture| {
        f.detail(&conv)
            .file_changes
            .into_iter()
            .map(|c| (c.tool_call_id, c.path, c.state))
            .collect::<Vec<_>>()
    };

    let w1 = keeper(&f, &conv, &response, "w1");
    w1.keep(&a_change("new.conf", "write_file")).unwrap();
    assert_eq!(
        states(&f),
        [(
            "w1".into(),
            "new.conf".into(),
            AiFileChangeState::Unfinished
        )]
    );
    w1.ended(Some("/home/ops/new.conf"));
    let w2 = keeper(&f, &conv, &response, "w2");
    w2.keep(&a_change("/srv/a", "write_file")).unwrap();
    w2.ended(None);
    keeper(&f, &conv, &response, "w3")
        .keep(&a_change("/srv/b", "write_file"))
        .unwrap();
    assert_eq!(
        states(&f),
        [
            (
                "w1".into(),
                "/home/ops/new.conf".into(),
                AiFileChangeState::Written
            ),
            ("w3".into(), "/srv/b".into(), AiFileChangeState::Unfinished),
        ]
    );

    keep_a_change(&f, &conv, &response, "e1", "/srv/b", "edit_file");
    let meta = |path: &str| crate::ai::files::ChangeMeta {
        server: "ops@db:22".into(),
        path: path.into(),
        tool: "write_file".into(),
        created: true,
        mode: None,
    };
    {
        let v = lock(&f.vault);
        assert!(crate::ai::changes::later_writes(
            &v,
            &revert_key(&conv, &response, "w3"),
            &meta("/srv/b")
        ));
        assert!(!crate::ai::changes::later_writes(
            &v,
            &revert_key(&conv, &response, "e1"),
            &meta("/srv/b")
        ));
        assert!(!crate::ai::changes::later_writes(
            &v,
            &revert_key(&conv, &response, "w1"),
            &meta("/home/ops/new.conf")
        ));
    }
    assert!(
        lock(&f.vault)
            .ai_mark_file_reverted(&revert_key(&conv, &response, "e1"))
            .unwrap()
    );
    assert!(!crate::ai::changes::later_writes(
        &lock(&f.vault),
        &revert_key(&conv, &response, "w3"),
        &meta("/srv/b")
    ));

    lock(&f.vault).lock();
    assert!(matches!(
        keeper(&f, &conv, &response, "w2").keep(&a_change("/srv/a", "write_file")),
        Err(crate::ai::files::Stop::Cancelled)
    ));
    lock(&f.vault).unlock(PW).unwrap();
    assert_eq!(states(&f).len(), 3);
    let small = keeper(&f, &conv, &response, "w5");
    small.keep(&a_change("/srv/d", "write_file")).unwrap();
    assert!(!small.dropped());
    small.ended(None);

    // The size limit dropped the oldest: listed as such, and not revertible. (Each change above
    // holds about 30 bytes.)
    let big = "x".repeat(usize::try_from(hatoba_core::AI_SNAPSHOTS_MAX_BYTES - 40).unwrap());
    lock(&f.vault)
        .ai_put_file_snapshot(&revert_key(&conv, &response, "big"), "{}", &big)
        .unwrap();
    let now: Vec<_> = states(&f)
        .into_iter()
        .map(|(call, _, state)| (call, state))
        .collect();
    assert_eq!(
        now[..3],
        [
            ("w1".to_owned(), AiFileChangeState::Dropped),
            ("w3".to_owned(), AiFileChangeState::Unfinished),
            ("e1".to_owned(), AiFileChangeState::Reverted),
        ]
    );
    f.result(&conv, "w1", AiToolStatus::Ok, "Created", None)
        .await
        .unwrap();
    for call in ["w2", "w3", "e1"] {
        f.result(&conv, call, AiToolStatus::Error, "Failed", None)
            .await
            .unwrap();
    }
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;
    let error = f
        .manager
        .file_revert(
            &f.vault,
            f.env.as_ref(),
            revert_key(&conv, &response, "w1"),
            Some("tab-1"),
            false,
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidInput);
    assert!(
        error.detail.contains("no longer be reverted"),
        "{}",
        error.detail
    );
    let diff = |call: &str| {
        f.manager
            .file_change_diff(&f.vault, revert_key(&conv, &response, call))
            .unwrap()
    };
    let w3 = diff("w3").unwrap();
    assert_eq!(
        (w3.path.as_str(), w3.before, w3.after.as_deref()),
        ("/srv/b", None, Some("new\n"))
    );
    assert!(diff("w1").is_none());
    assert_eq!(
        f.manager
            .file_change_diff(&f.vault, revert_key(&conv, &response, "nope"))
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
    assert_eq!(
        f.manager
            .file_revert(
                &f.vault,
                f.env.as_ref(),
                revert_key(&conv, &response, "w3"),
                None,
                true,
            )
            .await
            .unwrap(),
        AiFileRevert::Failed {
            reason: AiRevertFailure::Disconnected,
            detail: None
        }
    );
    let mut large = a_change("/srv/c", "write_file");
    large.content.after = "y".repeat(100);
    let keep = keeper(&f, &conv, &response, "w4");
    keep.keep(&large).unwrap();
    assert!(keep.dropped());
}

#[tokio::test]
async fn no_turn_starts_while_a_revert_runs() {
    let f = Fixture::new(vec![answer("Hello."), answer("Again.")]).await;
    let (started, sink) = f.send(None, "hi").await;
    let conv = started.conversation.id;
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);
    f.idle(&conv).await;

    let reverting = crate::ai::changes::Reverting::new(&f.manager.0, &conv);
    let refused = f
        .manager
        .send(
            &f.vault,
            f.env(),
            AiSendInput {
                conversation_id: Some(conv.clone()),
                text: "next".into(),
                context: f.context(),
            },
            Arc::new(Sink::default()),
        )
        .await
        .err()
        .unwrap();
    assert_eq!(refused.code, ErrorCode::InvalidInput);
    assert!(
        refused.detail.contains("being reverted"),
        "{}",
        refused.detail
    );
    assert_eq!(
        f.retry(&conv, f.context()).err().unwrap().code,
        ErrorCode::InvalidInput
    );
    let compact = f
        .manager
        .compact(&f.vault, f.env.as_ref(), &conv, &f.context(), None, &|_| {})
        .await
        .unwrap_err();
    assert!(
        compact.detail.contains("being reverted"),
        "{}",
        compact.detail
    );
    assert_eq!(f.detail(&conv).entries.len(), 2);
    drop(reverting);
    let (_, sink) = f.send(Some(&conv), "next").await;
    assert_eq!(sink.ended().await, AiTurnEndReason::Completed);

    let entries = |calls: &[&str]| crate::ai::entries::Entries {
        ids: vec!["e1".into()],
        list: vec![Arc::new(AiEntry::assistant(
            1,
            AssistantEntry {
                tool_calls: calls
                    .iter()
                    .map(|id| ToolCall {
                        id: (*id).into(),
                        name: "write_file".into(),
                        arguments: "{}".into(),
                    })
                    .collect(),
                finish: Finish::ToolCalls,
                ..AssistantEntry::default()
            },
        ))],
    };
    assert!(crate::ai::calls::shares_id(
        &entries(&["dup", "dup", "c3"]),
        "dup"
    ));
    assert!(!crate::ai::calls::shares_id(
        &entries(&["dup", "dup", "c3"]),
        "c3"
    ));

    // A revert note is about the call of the newest response before it with that id, also when
    // an older response used the same id.
    let response = |calls: &[&str]| entries(calls).list.remove(0);
    let list = [
        response(&["call_1"]),
        Arc::new(AiEntry::user(2, "next")),
        response(&["call_1", "call_2"]),
        Arc::new(AiEntry::user(4, "noted")),
    ];
    assert_eq!(
        crate::ai::notes::response_with_call(&list[..3], "call_1"),
        Some(2)
    );
    assert_eq!(
        crate::ai::notes::response_with_call(&list[..2], "call_1"),
        Some(0)
    );
    assert_eq!(
        crate::ai::notes::response_with_call(&list[..3], "call_2"),
        Some(2)
    );
    assert_eq!(
        crate::ai::notes::response_with_call(&list[..1], "call_2"),
        None
    );
}
