use super::*;

#[tokio::test]
async fn a_switch_of_permission_mode_is_noted_once_and_keeps_the_system_prompt() {
    use hatoba_ai::tools::{PermissionMode, permission_mode_block};

    let f = Fixture::new((0..5).map(|i| answer(&format!("Answer {i}."))).collect()).await;
    let bypass = || AiTurnContext {
        permission_mode: AiPermissionMode::Bypass,
        ..f.context()
    };
    let (manual, _) = f.exchange(None, "hello", f.context()).await;
    assert_eq!(
        f.user_texts(&manual),
        [format!(
            "{}hello",
            permission_mode_block(PermissionMode::Manual)
        )]
    );
    let (conv, _) = f.exchange(None, "first", bypass()).await;
    f.exchange(Some(&conv), "second", bypass()).await;
    f.exchange(Some(&conv), "third", f.context()).await;
    f.exchange(Some(&conv), "fourth", f.context()).await;
    assert_eq!(
        f.user_texts(&conv),
        [
            format!("{}first", permission_mode_block(PermissionMode::Bypass)),
            "second".to_owned(),
            format!("{}third", permission_mode_block(PermissionMode::Manual)),
            "fourth".to_owned(),
        ]
    );
    let requests = f.requests().await;
    let first = system_of(&requests[0]);
    assert!(requests.iter().all(|r| system_of(r) == first));
    assert!(
        first.contains(
            "\n- Permission mode: the newest <permission_mode> note says which mode applies.\n"
        ),
        "{first}"
    );
}

#[tokio::test]
async fn a_summary_carries_the_permission_mode_past_a_compaction() {
    use hatoba_ai::tools::{PermissionMode, permission_mode_block};

    let f = Fixture::new(vec![
        answer("First answer."),
        answer("SUMMARY: the disk is full."),
        answer("Next answer."),
    ])
    .await;
    let bypass = AiTurnContext {
        permission_mode: AiPermissionMode::Bypass,
        ..f.context()
    };
    let (conv, _) = f.exchange(None, "first question", bypass.clone()).await;
    let summary = f
        .manager
        .compact(&f.vault, f.env.as_ref(), &conv, &bypass, None, &|_| {})
        .await
        .unwrap();
    let note = permission_mode_block(PermissionMode::Bypass);
    let AiEntryView::Summary { text, .. } = &summary else {
        panic!("expected a summary, got {summary:?}");
    };
    assert_eq!(
        without_environment(text),
        format!("{note}SUMMARY: the disk is full.")
    );
    f.exchange(Some(&conv), "next question", bypass).await;
    assert_eq!(f.user_texts(&conv).last().unwrap(), "next question");
    let last = f.requests().await.pop().unwrap();
    let carried = user_messages(&last);
    assert!(
        carried[0].starts_with(&format!("{note}This conversation continues")),
        "{carried:?}"
    );
}

#[test]
fn the_mode_last_noted_reads_back_auto_too() {
    use hatoba_ai::tools::{PermissionMode, permission_mode_block};

    for mode in PermissionMode::ALL {
        let note = permission_mode_block(mode);
        let noted = vec![
            AiEntry::user(0, "first"),
            AiEntry::user(1, format!("{note}second")),
        ];
        assert_eq!(crate::ai::notes::noted_permission(&noted), Some(mode));
        let summarized = vec![AiEntry::summary(2, format!("{note}SUMMARY"))];
        assert_eq!(crate::ai::notes::noted_permission(&summarized), Some(mode));
    }
    assert_eq!(crate::ai::notes::noted_permission::<AiEntry>(&[]), None);
    let old = vec![AiEntry::user(0, "first"), AiEntry::summary(1, "SUMMARY")];
    assert_eq!(crate::ai::notes::noted_permission(&old), None);
}
