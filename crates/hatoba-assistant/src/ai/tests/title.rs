use super::*;

impl Fixture {
    async fn generate_title(&self, conversation_id: &str) -> AppResult<Option<String>> {
        let view = self
            .manager
            .generate_title(
                &self.vault,
                self.env.as_ref(),
                conversation_id,
                &self.context(),
            )
            .await?;
        Ok(view.map(|view| view.title))
    }

    fn title(&self, conversation_id: &str) -> String {
        self.detail(conversation_id).conversation.title
    }

    fn rename(&self, conversation_id: &str, title: &str) {
        let mut v = lock(&self.vault);
        let mut conversation = find_conversation(&v, conversation_id).unwrap();
        conversation.title = title.into();
        v.put(Some(conversation_id), Item::AiConversation(conversation))
            .unwrap();
    }

    fn set_quick_model(&self, provider_id: &str, model_id: &str) {
        let mut v = lock(&self.vault);
        let mut settings = v.settings();
        settings.ai.quick_model = Some(hatoba_core::model::AiModelRef {
            provider_id: provider_id.into(),
            model_id: model_id.into(),
        });
        v.put(Some(SETTINGS_ID), Item::Settings(settings)).unwrap();
    }

    fn move_provider(&self, base_url: String) {
        let mut v = lock(&self.vault);
        let mut provider = v
            .get(&self.provider_id)
            .and_then(Item::as_ai_provider)
            .cloned()
            .unwrap();
        provider.base_url = base_url;
        v.put(Some(&self.provider_id), Item::AiProvider(provider))
            .unwrap();
    }
}

#[tokio::test]
async fn a_generated_title_takes_the_place_of_the_first_message() {
    let f = Fixture::new(vec![
        answer("The disk is full."),
        answer("“Failed nginx build.”"),
    ])
    .await;
    let text = "<terminal_selection host=\"web-1\" lines=\"1\">\nerror: boom\n\
                </terminal_selection>\n\nwhy does it fail?\nit worked yesterday";
    let (conv, _) = f.exchange(None, text, f.context()).await;
    assert_eq!(f.title(&conv), "why does it fail?");
    let stored = f.entries(&conv);
    let changes = f.env.changes.load(Ordering::SeqCst);

    assert_eq!(
        f.generate_title(&conv).await.unwrap().as_deref(),
        Some("Failed nginx build")
    );
    assert_eq!(f.title(&conv), "Failed nginx build");
    assert_eq!(f.entries(&conv), stored);
    assert_eq!(f.env.changes.load(Ordering::SeqCst), changes + 1);
    let request = &f.requests().await[1];
    assert_eq!(request["model"], "m1");
    assert_eq!(request["reasoning_effort"], "low");
    assert!(tool_names(request).is_empty());
    assert_eq!(
        messages(request)[..],
        [
            json!({"role": "system", "content": TITLE_INSTRUCTIONS}),
            json!({
                "role": "user",
                "content": "<first_message>\nwhy does it fail?\nit worked yesterday\n</first_message>",
            }),
        ]
    );

    // The title is no longer the message's, so a second request has nothing to do.
    assert_eq!(f.generate_title(&conv).await.unwrap(), None);
    assert_eq!(f.requests().await.len(), 2);
}

#[tokio::test]
async fn the_quick_model_writes_titles_and_the_conversations_model_does_without_one() {
    let f = Fixture::new(vec![
        answer("Done."),
        answer("Disk check"),
        answer("Done."),
        answer("Load check"),
    ])
    .await;
    f.add_model("small", "Small");
    f.set_quick_model(&f.provider_id, "small");
    let (conv, _) = f.exchange(None, "check the disk", f.context()).await;
    assert_eq!(
        f.generate_title(&conv).await.unwrap().as_deref(),
        Some("Disk check")
    );

    // As when another device deleted its provider.
    f.set_quick_model("gone", "small");
    let (conv, _) = f.exchange(None, "check the load", f.context()).await;
    assert_eq!(
        f.generate_title(&conv).await.unwrap().as_deref(),
        Some("Load check")
    );
    let models: Vec<Value> = f
        .requests()
        .await
        .iter()
        .map(|request| request["model"].clone())
        .collect();
    assert_eq!(models, ["m1", "small", "m1", "m1"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_title_the_user_gave_stays() {
    let f = Fixture::new(vec![
        answer("Done."),
        answer("Disk check").set_delay(Duration::from_millis(500)),
    ])
    .await;
    let (conv, _) = f.exchange(None, "check the disk", f.context()).await;
    let ((), generated) = tokio::join!(
        async {
            f.wait_for_requests(2).await;
            f.rename(&conv, "Mine");
        },
        f.generate_title(&conv)
    );
    assert_eq!(generated.unwrap(), None);
    assert_eq!(f.title(&conv), "Mine");

    assert_eq!(f.generate_title(&conv).await.unwrap(), None);
    assert_eq!(f.requests().await.len(), 2);
}

#[tokio::test]
async fn a_reply_that_cannot_be_a_title_ends_the_request() {
    for reply in [
        text_delta("Sure! Run this:\ndf -h"),
        text_delta(&"a".repeat(200)),
        text_delta(&format!("<think>{}", "a".repeat(20_000))),
        json!({"choices": [{"index": 0, "delta": {"reasoning_content": "a".repeat(20_000)}}]}),
    ] {
        let f = Fixture::new(vec![answer("Done.")]).await;
        let (conv, _) = f.exchange(None, "check the disk", f.context()).await;
        // Its reply never ends.
        let (base_url, _) = stalling_server(&[reply]).await;
        f.move_provider(base_url);
        let generated = tokio::time::timeout(Duration::from_secs(20), f.generate_title(&conv))
            .await
            .expect("the request went on");
        assert_eq!(generated.unwrap(), None);
        assert_eq!(f.title(&conv), "check the disk");
    }
}

#[tokio::test]
async fn thinking_at_the_start_of_the_text_is_no_part_of_the_title() {
    let f = Fixture::new(vec![
        answer("Done."),
        sse(&[
            text_delta("<think>\nThe user asks\n"),
            text_delta("about the disk.\n</think>\n\nDisk check"),
            json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]}),
        ]),
    ])
    .await;
    let (conv, _) = f.exchange(None, "check the disk", f.context()).await;
    assert_eq!(
        f.generate_title(&conv).await.unwrap().as_deref(),
        Some("Disk check")
    );
    assert_eq!(title("<think>\nThe user asks"), None);
}

#[test]
fn a_generated_title_is_one_short_line() {
    assert_eq!(
        title(" Nginx 502 on web-1 \n").as_deref(),
        Some("Nginx 502 on web-1")
    );
    assert_eq!(title("\"Disk usage.\"").as_deref(), Some("Disk usage"));
    assert_eq!(
        title("「排查 nginx 502」").as_deref(),
        Some("排查 nginx 502")
    );
    assert_eq!(title("清理日志。").as_deref(), Some("清理日志"));
    assert_eq!(title(""), None);
    assert_eq!(title("\"\""), None);
    assert_eq!(title("Sure! Run this:\ndf -h"), None);
    assert_eq!(title(&"a".repeat(81)), None);
}
