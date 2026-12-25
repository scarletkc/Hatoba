//! Views say only whether an API key is saved. A saved key goes to the WebView only from
//! `ai_provider_show_key` and `search_provider_show_key`, when the user asks to see it (§3.2).

use std::sync::Arc;

use hatoba_ai::AiError;
use hatoba_ai::models::TestOutcome;
use hatoba_ai::provider::{ProviderConfig, validate_base_url};
use hatoba_ai::web::SearchConfig;
use hatoba_assistant::ai::conn::Conn;
use hatoba_assistant::ai::{
    AiEnv, EventSink, MAX_TITLE_CHARS, chatgpt, conversation_view, conversation_view_at,
    drop_levels_of_old_protocol, find_conversation, model_spec, models_dev,
};
use hatoba_assistant::dropped;
use hatoba_assistant::settings::{find_search_provider, save_ai_settings};
use hatoba_core::model::{
    AiConversation, AiModel as CoreModel, AiModelRef as CoreRef, AiProtocol as CoreProtocol,
    AiProvider, AiSettings, Item, SETTINGS_ID, SearchKind as CoreSearchKind, SearchProvider,
};
use hatoba_core::{SnapshotKey, Vault};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use zeroize::Zeroizing;

use crate::dto::{
    AiAutoVerdict, AiChatgptSignIn, AiChatgptView, AiConversationDetail, AiConversationView,
    AiEffort, AiEntryView, AiFileChange, AiFilePreview, AiFileRevert, AiHostFile, AiHostListing,
    AiJudgeSampleOutcome, AiModel, AiModelRef, AiProviderInput, AiProviderView, AiRetry,
    AiSearchHit, AiSendInput, AiSendStarted, AiSettingsPatch, AiSettingsView, AiSideAnswer,
    AiSideEvent, AiSideQuestionInput, AiSkillCommand, AiTestFailure, AiTestResult,
    AiToolResultInput, AiToolRun, AiTurnContext, AiTurnEvent, DroppedFile, SearchKind,
    SearchProviderInput, SearchProviderView, SignInLink, SignInPageInput,
};
use crate::error::{AppError, AppResult};
use crate::state::{AppState, blocking, state};
use crate::sync;

const TEST_QUERY: &str = "Hatoba SSH client";

struct AppEnv(AppHandle);

impl AiEnv for AppEnv {
    // The assistant writes only its own items here: conversations, messages and memories.
    fn changed(&self) {
        sync::local_ai_change(&self.0);
    }

    fn session(&self, session_id: &str) -> Option<Conn> {
        let state = state(&self.0);
        match state.ssh.get(session_id) {
            Ok(live) => Some(Conn::Ssh(live.session.clone())),
            Err(_) => state
                .local
                .find(session_id)
                .map(|l| Conn::Local(l.session.clone())),
        }
    }

    fn app_version(&self) -> String {
        self.0.package_info().version.to_string()
    }
}

struct TurnChannel(Channel<AiTurnEvent>);

impl EventSink for TurnChannel {
    fn send(&self, event: AiTurnEvent) {
        // The page may be gone; the turn goes on and its entries are stored.
        let _ = self.0.send(event);
    }
}

pub(crate) fn provider_view(v: &Vault, id: &str, p: &AiProvider) -> AiProviderView {
    AiProviderView {
        id: id.to_owned(),
        name: p.name.clone(),
        protocol: p.protocol.into(),
        base_url: p.base_url.clone(),
        has_api_key: !p.api_key.is_empty(),
        auth_header: p.auth_header.into(),
        // What a row leaves unknown shows as models.dev has it, as requests use it.
        models: p
            .models
            .iter()
            .map(|m| {
                let spec = model_spec(p, m);
                AiModel {
                    id: m.id.clone(),
                    name: m.name.clone(),
                    context_window: spec.context_window,
                    max_output_tokens: spec.max_output_tokens,
                    efforts: spec
                        .efforts
                        .map(|levels| levels.into_iter().map(Into::into).collect()),
                    adaptive_thinking: spec.adaptive_thinking,
                }
            })
            .collect(),
        chatgpt: p.chatgpt.as_ref().map(|account| AiChatgptView {
            email: account.email.clone(),
            status: chatgpt::status(v, id).into(),
        }),
        updated_at: p.updated_at,
    }
}

pub(crate) fn search_provider_view(id: &str, p: &SearchProvider) -> SearchProviderView {
    SearchProviderView {
        id: id.to_owned(),
        kind: p.kind.into(),
        base_url: p.base_url.clone(),
        has_api_key: !p.api_key.is_empty(),
        updated_at: p.updated_at,
    }
}

fn model_ref_view(m: &CoreRef) -> AiModelRef {
    AiModelRef {
        provider_id: m.provider_id.clone(),
        model_id: m.model_id.clone(),
    }
}

fn ai_settings_view(s: &AiSettings) -> AiSettingsView {
    AiSettingsView {
        default_model: s.default_model.as_ref().map(model_ref_view),
        default_effort: s.default_effort.map(Into::into),
        search_provider_id: s.search_provider_id.clone(),
        native_search: s.native_search,
        builtin_skill_enabled: s.builtin_skill_enabled,
        custom_instructions: s.custom_instructions.clone(),
        send_terminal_screen: s.send_terminal_screen,
        judge_model: s.judge_model.as_ref().map(model_ref_view),
        quick_model: s.quick_model.as_ref().map(model_ref_view),
        memory: s.memory,
        text_size: s.text_size,
        auto_compact_limit: s.auto_compact_limit,
    }
}

fn test_result(outcome: TestOutcome) -> AiTestResult {
    AiTestResult {
        ok: outcome.ok,
        failure: outcome.failure.map(Into::into),
        status: outcome.status,
        message: outcome.message,
    }
}

fn search_test_failure(e: &AiError) -> AiTestResult {
    let failure = match e {
        AiError::InvalidUrl(_) => AiTestFailure::InvalidUrl,
        AiError::Config(_)
        | AiError::Http {
            status: 401 | 403, ..
        } => AiTestFailure::Auth,
        AiError::Network(_) | AiError::Connect(_) | AiError::Setup(_) => AiTestFailure::Network,
        _ => AiTestFailure::Other,
    };
    AiTestResult {
        ok: false,
        failure: Some(failure),
        status: e.status(),
        message: Some(e.detail()),
    }
}

/// `None` keeps `saved`, `""` clears it.
fn api_key(input: Option<&str>, saved: Option<&Zeroizing<String>>) -> Zeroizing<String> {
    match (input, saved) {
        (Some(key), _) => Zeroizing::new(key.trim().to_owned()),
        (None, Some(saved)) => saved.clone(),
        (None, None) => Zeroizing::new(String::new()),
    }
}

fn checked_base_url(base_url: &str) -> AppResult<String> {
    let base_url = base_url.trim();
    if base_url.is_empty() {
        return Err(AppError::invalid("base_url", "the base URL is required"));
    }
    validate_base_url(base_url).map_err(|e| AppError::invalid("base_url", e.to_string()))?;
    Ok(base_url.to_owned())
}

fn find_provider(v: &Vault, id: &str) -> AppResult<AiProvider> {
    v.get(id)
        .and_then(Item::as_ai_provider)
        .cloned()
        .ok_or_else(|| AppError::not_found("provider"))
}

/// Thinking levels are stored lowest first, each once.
fn models_from(models: &[AiModel]) -> AppResult<Vec<CoreModel>> {
    let mut out: Vec<CoreModel> = Vec::with_capacity(models.len());
    for m in models {
        let id = m.id.trim();
        if id.is_empty() {
            return Err(AppError::invalid("models", "a model has no id"));
        }
        if out.iter().any(|o| o.id == id) {
            return Err(AppError::invalid(
                "models",
                format!("the model {id} is listed twice"),
            ));
        }
        let name = m.name.trim();
        let efforts = m.efforts.as_ref().map(|levels| {
            let mut levels: Vec<hatoba_core::model::AiEffort> =
                levels.iter().copied().map(Into::into).collect();
            levels.sort_unstable();
            levels.dedup();
            levels
        });
        out.push(CoreModel {
            id: id.to_owned(),
            name: if name.is_empty() { id } else { name }.to_owned(),
            context_window: m.context_window.filter(|n| *n > 0),
            max_output_tokens: m.max_output_tokens.filter(|n| *n > 0),
            efforts,
            adaptive_thinking: m.adaptive_thinking,
        });
    }
    Ok(out)
}

pub(crate) fn save_provider(
    v: &mut Vault,
    input: &AiProviderInput,
    base_url: String,
) -> AppResult<AiProviderView> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(AppError::invalid("name", "name is required"));
    }
    if name.chars().count() > 100 {
        return Err(AppError::invalid("name", "name is too long"));
    }
    let existing = match &input.id {
        Some(id) => Some(find_provider(v, id)?),
        None => None,
    };
    let chatgpt = existing.as_ref().and_then(|p| p.chatgpt.clone());
    let mut provider = if chatgpt.is_some() {
        // A ChatGPT provider keeps its account, protocol and URL; the form edits the name and the
        // models.
        AiProvider {
            name: name.to_owned(),
            protocol: CoreProtocol::Responses,
            base_url: chatgpt::BASE_URL.to_owned(),
            models: models_from(&input.models)?,
            chatgpt,
            ..AiProvider::default()
        }
    } else {
        AiProvider {
            name: name.to_owned(),
            protocol: input.protocol.into(),
            base_url,
            api_key: api_key(
                input.api_key.as_deref(),
                existing.as_ref().map(|p| &p.api_key),
            ),
            auth_header: input.auth_header.into(),
            models: models_from(&input.models)?,
            chatgpt: None,
            updated_at: 0,
        }
    };
    if let Some(before) = &existing {
        drop_levels_of_old_protocol(before, &mut provider);
    }
    let id = v.put(input.id.as_deref(), Item::AiProvider(provider))?;
    Ok(provider_view(v, &id, &find_provider(v, &id)?))
}

/// With an id, a `None` key is the saved key, and a ChatGPT provider is what its saved item says.
pub(crate) fn provider_config_for(v: &Vault, input: &AiProviderInput) -> AppResult<ProviderConfig> {
    if let Some(id) = &input.id {
        let saved = find_provider(v, id)?;
        if saved.chatgpt.is_some() {
            return Ok(hatoba_assistant::ai::provider_config(id, &saved));
        }
    }
    let saved = match (&input.api_key, &input.id) {
        (None, Some(id)) => Some(find_provider(v, id)?.api_key),
        _ => None,
    };
    Ok(ProviderConfig {
        protocol: input.protocol.into(),
        base_url: input.base_url.trim().to_owned(),
        api_key: api_key(input.api_key.as_deref(), saved.as_ref()),
        auth_header: input.auth_header.into(),
        chatgpt: None,
    })
}

pub(crate) fn delete_provider(v: &mut Vault, id: &str) -> AppResult<()> {
    find_provider(v, id)?;
    v.delete(id)?;
    let mut settings = v.settings();
    let mut changed = false;
    for chosen in [
        &mut settings.ai.default_model,
        &mut settings.ai.judge_model,
        &mut settings.ai.quick_model,
    ] {
        if chosen.as_ref().is_some_and(|m| m.provider_id == id) {
            *chosen = None;
            changed = true;
        }
    }
    if changed {
        v.put(Some(SETTINGS_ID), Item::Settings(settings))?;
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn ai_providers_list(state: State<'_, AppState>) -> AppResult<Vec<AiProviderView>> {
    state
        .with_unlocked_blocking(|v| {
            let mut list: Vec<AiProviderView> = v
                .ai_providers()
                .iter()
                .map(|(id, p)| provider_view(v, id, p))
                .collect();
            list.sort_by_cached_key(|p| p.name.to_lowercase());
            Ok(list)
        })
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_provider_save(
    app: AppHandle,
    state: State<'_, AppState>,
    input: AiProviderInput,
) -> AppResult<AiProviderView> {
    let base_url = checked_base_url(&input.base_url)?;
    let view = state
        .with_unlocked_blocking(move |v| save_provider(v, &input, base_url))
        .await?;
    sync::local_change(&app);
    Ok(view)
}

#[tauri::command]
#[specta::specta]
pub async fn ai_provider_delete(app: AppHandle, id: String) -> AppResult<()> {
    let delete_id = id.clone();
    let signed_in = blocking(move || {
        let st = state(&app);
        let signed_in = st.with_unlocked(|v| {
            let signed_in = chatgpt::credentials(v, &delete_id).is_some();
            delete_provider(v, &delete_id)?;
            Ok(signed_in)
        })?;
        sync::local_change(&app);
        Ok(signed_in)
    })
    .await?;
    // This device's session of a ChatGPT provider goes with it, revoked at OpenAI.
    if signed_in {
        tauri::async_runtime::spawn(async move {
            let revoked = chatgpt::sessions()
                .sign_out(&id, &tokio_util::sync::CancellationToken::new())
                .await;
            tracing::info!(revoked = ?revoked.ok(), "ChatGPT session of a deleted provider ended");
        });
    }
    Ok(())
}

/// Waits until the browser comes back (at most 15 minutes), `ai_chatgpt_sign_in_cancel` cancels it,
/// or the vault locks. `link` gets the sign-in's address once its page is ready.
#[tauri::command]
#[specta::specta]
pub async fn ai_chatgpt_sign_in(
    app: AppHandle,
    state: State<'_, AppState>,
    provider_id: Option<String>,
    page: SignInPageInput,
    link: Channel<SignInLink>,
) -> AppResult<AiChatgptSignIn> {
    let sessions = chatgpt::sessions();
    // Registered before reading, so a lock either came first (making the read fail as locked) or
    // cancels the sign-in.
    let op = state.ai.background_op();
    let req_provider_id = provider_id.clone();
    let request = state
        .with_unlocked_blocking(move |v| chatgpt::sign_in_request(v, req_provider_id.as_deref()))
        .await?;
    let cancel = state.ai.chatgpt_sign_in_started(op.token());
    let sign_in = hatoba_ai::chatgpt::oauth::SignIn::start(sessions.endpoints(), &request)
        .await?
        .with_pages(crate::sign_in_page::pages(&page));
    crate::sign_in_page::open(
        &app,
        sign_in.url().as_str(),
        sign_in.shareable_url().as_str(),
        &link,
    );
    let credentials = sign_in
        .finish(&state.ai.http(), &cancel)
        .await
        .map_err(|e| {
            tracing::info!(
                kind = hatoba_assistant::ai::error_kind(&e),
                "ChatGPT sign-in failed"
            );
            AppError::from(e)
        })?;
    let account = chatgpt::account_of(&credentials);
    let stored = state
        .with_unlocked_blocking(move |v| match &provider_id {
            Some(id) => {
                let mut provider = find_provider(v, id)?;
                if provider.chatgpt.as_ref() != Some(&account) {
                    provider.chatgpt = Some(account);
                    v.put(Some(id), Item::AiProvider(provider))?;
                }
                Ok((id.clone(), false))
            }
            // An account that has a provider already, such as one synced from another device,
            // signs in to it instead of adding another; the provider keeps its client id.
            None => match chatgpt::provider_of_account(v, &account.subject) {
                Some((id, mut provider)) => {
                    if let Some(kept) = provider
                        .chatgpt
                        .as_mut()
                        .filter(|kept| kept.email != account.email)
                    {
                        kept.email = account.email;
                        v.put(Some(&id), Item::AiProvider(provider))?;
                    }
                    Ok((id, false))
                }
                None => Ok((
                    v.put(
                        None,
                        Item::AiProvider(AiProvider {
                            name: chatgpt::PROVIDER_NAME.to_owned(),
                            protocol: CoreProtocol::Responses,
                            base_url: chatgpt::BASE_URL.to_owned(),
                            chatgpt: Some(account),
                            ..AiProvider::default()
                        }),
                    )?,
                    true,
                )),
            },
        })
        .await;
    let stored = match stored {
        Ok(stored) => match sessions.signed_in(&stored.0, &credentials).await {
            Ok(()) => Ok(stored),
            Err(e) => Err(e.into()),
        },
        Err(e) => Err(e),
    };
    // A session this device cannot keep, for example because the vault locked meanwhile, is
    // ended at OpenAI.
    let (id, first_sign_in) = stored.inspect_err(|_| sessions.revoke_later(credentials.clone()))?;
    // A provider without models, such as a new one or one whose earlier sign-in did not allow
    // plan use, gets the account's models.
    let plan_enabled = credentials.plan_enabled();
    let cfg_id = id.clone();
    let config = state
        .with_unlocked_blocking(move |v| {
            let provider = find_provider(v, &cfg_id)?;
            Ok((plan_enabled && provider.models.is_empty())
                .then(|| hatoba_assistant::ai::provider_config(&cfg_id, &provider)))
        })
        .await?;
    if let Some(config) = config {
        // The sign-in is done, so Cancel no longer stops it; a lock still does.
        match hatoba_ai::models::list_models(&state.ai.http(), &config, op.token()).await {
            Ok(models) => {
                let save_id = id.clone();
                state
                    .with_unlocked_blocking(move |v| {
                        let mut provider = find_provider(v, &save_id)?;
                        // Models saved or synced meanwhile stay.
                        if !provider.models.is_empty() {
                            return Ok(());
                        }
                        provider.models = models
                            .into_iter()
                            .map(|m| CoreModel {
                                id: m.id,
                                name: m.name,
                                context_window: m.context_window,
                                max_output_tokens: m.max_output_tokens,
                                efforts: m.efforts.map(|levels| {
                                    levels
                                        .into_iter()
                                        .map(AiEffort::from)
                                        .map(Into::into)
                                        .collect()
                                }),
                                adaptive_thinking: m.adaptive_thinking,
                            })
                            .collect();
                        v.put(Some(&save_id), Item::AiProvider(provider))?;
                        Ok(())
                    })
                    .await?;
            }
            Err(e) => tracing::info!(
                kind = hatoba_assistant::ai::error_kind(&e),
                status = ?e.status(),
                "ChatGPT model list failed after the sign-in"
            ),
        }
    }
    drop(op);
    sync::local_change(&app);
    let provider = state
        .with_unlocked_blocking(move |v| Ok(provider_view(v, &id, &find_provider(v, &id)?)))
        .await?;
    tracing::info!(first_sign_in, "signed in with ChatGPT");
    Ok(AiChatgptSignIn {
        provider,
        first_sign_in,
    })
}

#[tauri::command]
#[specta::specta]
pub fn ai_chatgpt_sign_in_cancel(state: State<'_, AppState>) {
    state.ai.chatgpt_sign_in_cancel();
}

/// Returns whether OpenAI confirmed the revocation; the session is gone from this device either
/// way, and the provider keeps its account for the next sign-in.
#[tauri::command]
#[specta::specta]
pub async fn ai_chatgpt_sign_out(
    state: State<'_, AppState>,
    provider_id: String,
) -> AppResult<bool> {
    let op = state.ai.background_op();
    let check_id = provider_id.clone();
    state
        .with_unlocked_blocking(move |v| {
            chatgpt::chatgpt_account(v, &check_id)?;
            Ok(())
        })
        .await?;
    let revoked = chatgpt::sessions()
        .sign_out(&provider_id, op.token())
        .await?;
    tracing::info!(revoked, "signed out of ChatGPT");
    Ok(revoked)
}

/// A provider that signs in with a ChatGPT account has no key, and its tokens are never shown.
#[tauri::command]
#[specta::specta]
pub async fn ai_provider_show_key(state: State<'_, AppState>, id: String) -> AppResult<String> {
    state
        .with_unlocked_blocking(move |v| shown_key(&find_provider(v, &id)?.api_key))
        .await
}

fn shown_key(key: &Zeroizing<String>) -> AppResult<String> {
    if key.is_empty() {
        return Err(AppError::invalid("api_key", "no API key is saved"));
    }
    Ok(key.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn ai_provider_models(
    state: State<'_, AppState>,
    input: AiProviderInput,
) -> AppResult<Vec<AiModel>> {
    // Registered before reading, so a lock either came first or aborts the request.
    let op = state.ai.background_op();
    let config = state
        .with_unlocked_blocking(move |v| provider_config_for(v, &input))
        .await?;
    let mut models = hatoba_ai::models::list_models_unfilled(&state.ai.http(), &config, op.token())
        .await
        .map_err(|e| {
            tracing::info!(
                kind = hatoba_assistant::ai::error_kind(&e),
                status = ?e.status(),
                "AI model list failed"
            );
            AppError::from(e)
        })?;
    models_dev::fill_list(state.ai.http(), config.protocol, &mut models).await;
    Ok(models
        .into_iter()
        .map(|m| AiModel {
            id: m.id,
            name: m.name,
            context_window: m.context_window,
            max_output_tokens: m.max_output_tokens,
            efforts: m
                .efforts
                .map(|levels| levels.into_iter().map(Into::into).collect()),
            adaptive_thinking: m.adaptive_thinking,
        })
        .collect())
}

#[tauri::command]
#[specta::specta]
pub async fn ai_provider_test(
    state: State<'_, AppState>,
    input: AiProviderInput,
) -> AppResult<AiTestResult> {
    let model = input.models.first().map(|m| m.id.trim().to_owned());
    let op = state.ai.background_op();
    let config = state
        .with_unlocked_blocking(move |v| provider_config_for(v, &input))
        .await?;
    let outcome =
        hatoba_ai::models::test_connection(&state.ai.http(), &config, model.as_deref(), op.token())
            .await;
    tracing::info!(ok = outcome.ok, failure = ?outcome.failure, status = ?outcome.status, "AI provider test");
    Ok(test_result(outcome))
}

pub(crate) fn save_search_provider(
    v: &mut Vault,
    input: &SearchProviderInput,
    base_url: Option<String>,
) -> AppResult<SearchProviderView> {
    let existing = match &input.id {
        Some(id) => Some(find_search_provider(v, id)?),
        None => None,
    };
    let kind = CoreSearchKind::from(input.kind);
    let api_key = if kind == CoreSearchKind::Searxng {
        Zeroizing::new(String::new())
    } else {
        // A key saved for another kind of service is not reused.
        let saved = existing
            .as_ref()
            .filter(|p| p.kind == kind)
            .map(|p| &p.api_key);
        let key = api_key(input.api_key.as_deref(), saved);
        if key.is_empty() {
            return Err(AppError::invalid("api_key", "an API key is required"));
        }
        key
    };
    let provider = SearchProvider {
        kind,
        base_url: if kind == CoreSearchKind::Searxng {
            base_url
        } else {
            None
        },
        api_key,
        updated_at: 0,
    };
    let id = v.put(input.id.as_deref(), Item::SearchProvider(provider))?;
    Ok(search_provider_view(&id, &find_search_provider(v, &id)?))
}

fn search_config_for(v: &Vault, input: &SearchProviderInput) -> AppResult<SearchConfig> {
    let kind = CoreSearchKind::from(input.kind);
    let saved = match (&input.api_key, &input.id) {
        (None, Some(id)) => Some(find_search_provider(v, id)?).filter(|p| p.kind == kind),
        _ => None,
    };
    Ok(SearchConfig {
        kind: input.kind.into(),
        base_url: input
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .map(str::to_owned),
        api_key: api_key(input.api_key.as_deref(), saved.as_ref().map(|p| &p.api_key)),
    })
}

pub(crate) fn delete_search_provider(v: &mut Vault, id: &str) -> AppResult<()> {
    find_search_provider(v, id)?;
    v.delete(id)?;
    let mut settings = v.settings();
    if settings.ai.search_provider_id.as_deref() == Some(id) {
        settings.ai.search_provider_id = None;
        v.put(Some(SETTINGS_ID), Item::Settings(settings))?;
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn search_providers_list(
    state: State<'_, AppState>,
) -> AppResult<Vec<SearchProviderView>> {
    state
        .with_unlocked_blocking(|v| {
            let mut list: Vec<SearchProviderView> = v
                .search_providers()
                .iter()
                .map(|(id, p)| search_provider_view(id, p))
                .collect();
            list.sort_by_key(|p| p.updated_at);
            Ok(list)
        })
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn search_provider_save(
    app: AppHandle,
    state: State<'_, AppState>,
    input: SearchProviderInput,
) -> AppResult<SearchProviderView> {
    let base_url = match input.kind {
        SearchKind::Searxng => Some(checked_base_url(
            input.base_url.as_deref().unwrap_or_default(),
        )?),
        SearchKind::Brave | SearchKind::Tavily => None,
    };
    let view = state
        .with_unlocked_blocking(move |v| save_search_provider(v, &input, base_url))
        .await?;
    sync::local_change(&app);
    Ok(view)
}

#[tauri::command]
#[specta::specta]
pub async fn search_provider_delete(app: AppHandle, id: String) -> AppResult<()> {
    blocking(move || {
        state(&app).with_unlocked(|v| delete_search_provider(v, &id))?;
        sync::local_change(&app);
        Ok(())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn search_provider_show_key(state: State<'_, AppState>, id: String) -> AppResult<String> {
    state
        .with_unlocked_blocking(move |v| shown_key(&find_search_provider(v, &id)?.api_key))
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn search_provider_test(
    state: State<'_, AppState>,
    input: SearchProviderInput,
) -> AppResult<AiTestResult> {
    let op = state.ai.background_op();
    let config = state
        .with_unlocked_blocking(move |v| search_config_for(v, &input))
        .await?;
    let result =
        hatoba_ai::web::web_search(&state.ai.http(), &config, TEST_QUERY, op.token()).await;
    Ok(match result {
        Ok(_) => AiTestResult {
            ok: true,
            failure: None,
            status: None,
            message: None,
        },
        Err(e) => {
            tracing::info!(kind = hatoba_assistant::ai::error_kind(&e), status = ?e.status(), "search provider test failed");
            search_test_failure(&e)
        }
    })
}

#[tauri::command]
#[specta::specta]
pub async fn ai_settings_get(state: State<'_, AppState>) -> AppResult<AiSettingsView> {
    state
        .with_unlocked_blocking(|v| Ok(ai_settings_view(&v.settings().ai)))
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_settings_save(app: AppHandle, patch: AiSettingsPatch) -> AppResult<()> {
    blocking(move || {
        if state(&app).with_unlocked(|v| save_ai_settings(v, &patch))? {
            sync::local_change(&app);
        }
        Ok(())
    })
    .await
}

fn update_conversation(
    v: &mut Vault,
    id: &str,
    change: impl FnOnce(&mut AiConversation),
) -> AppResult<AiConversationView> {
    let mut conversation = find_conversation(v, id)?;
    let before = conversation.clone();
    change(&mut conversation);
    if conversation != before {
        v.put(Some(id), Item::AiConversation(conversation))?;
    }
    Ok(conversation_view(v, id, &find_conversation(v, id)?))
}

pub(crate) fn rename_conversation(
    v: &mut Vault,
    id: &str,
    title: &str,
) -> AppResult<AiConversationView> {
    let title = title.trim();
    if !(1..=MAX_TITLE_CHARS).contains(&title.chars().count()) {
        return Err(AppError::invalid(
            "title",
            format!("the title must be 1 to {MAX_TITLE_CHARS} characters"),
        ));
    }
    update_conversation(v, id, |c| title.clone_into(&mut c.title))
}

#[tauri::command]
#[specta::specta]
pub async fn ai_conversations_list(
    state: State<'_, AppState>,
) -> AppResult<Vec<AiConversationView>> {
    state
        .with_unlocked_blocking(|v| {
            let last = v.ai_last_activities();
            Ok(v.ai_conversations()
                .iter()
                .map(|(id, c)| conversation_view_at(id, c, last.get(id).copied().unwrap_or(0)))
                .collect())
        })
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_conversation_get(
    state: State<'_, AppState>,
    id: String,
) -> AppResult<AiConversationDetail> {
    let (ai, vault) = (state.ai.clone(), state.vault.clone());
    blocking(move || ai.conversation_detail(&vault, &id)).await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_conversation_rename(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    title: String,
) -> AppResult<AiConversationView> {
    let view = state
        .with_unlocked_blocking(move |v| rename_conversation(v, &id, &title))
        .await?;
    sync::local_ai_change(&app);
    Ok(view)
}

#[tauri::command]
#[specta::specta]
pub async fn ai_conversation_pin(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    pinned: bool,
) -> AppResult<AiConversationView> {
    let view = state
        .with_unlocked_blocking(move |v| update_conversation(v, &id, |c| c.pinned = pinned))
        .await?;
    sync::local_ai_change(&app);
    Ok(view)
}

#[tauri::command]
#[specta::specta]
pub async fn ai_conversation_delete(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> AppResult<()> {
    let (ai, vault) = (state.ai.clone(), state.vault.clone());
    blocking(move || ai.delete_conversation(&vault, &AppEnv(app), &id)).await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_conversation_fork(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    entry_id: Option<String>,
    title: String,
) -> AppResult<AiConversationView> {
    let (ai, vault) = (state.ai.clone(), state.vault.clone());
    blocking(move || ai.fork_conversation(&vault, &AppEnv(app), &id, entry_id.as_deref(), &title))
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_send(
    app: AppHandle,
    state: State<'_, AppState>,
    input: AiSendInput,
    channel: Channel<AiTurnEvent>,
) -> AppResult<AiSendStarted> {
    let sink: Arc<dyn EventSink> = Arc::new(TurnChannel(channel));
    let (started, task) = state
        .ai
        .send(&state.vault, Arc::new(AppEnv(app)), input, sink)
        .await?;
    tauri::async_runtime::spawn(task);
    Ok(started)
}

#[tauri::command]
#[specta::specta]
pub async fn ai_retry(
    app: AppHandle,
    state: State<'_, AppState>,
    conversation_id: String,
    context: AiTurnContext,
    channel: Channel<AiTurnEvent>,
) -> AppResult<()> {
    let sink: Arc<dyn EventSink> = Arc::new(TurnChannel(channel));
    let task = state.ai.retry(
        &state.vault,
        Arc::new(AppEnv(app)),
        conversation_id,
        context,
        sink,
    )?;
    tauri::async_runtime::spawn(task);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn ai_tool_result(
    app: AppHandle,
    state: State<'_, AppState>,
    conversation_id: String,
    tool_call_id: String,
    result: AiToolResultInput,
) -> AppResult<AiEntryView> {
    state
        .ai
        .tool_result(
            &state.vault,
            &AppEnv(app),
            &conversation_id,
            &tool_call_id,
            &result,
        )
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_file_preview(
    app: AppHandle,
    state: State<'_, AppState>,
    conversation_id: String,
    tool_call_id: String,
    session_id: Option<String>,
    edited_arguments: Option<String>,
) -> AppResult<AiFilePreview> {
    state
        .ai
        .file_preview(
            &state.vault,
            &AppEnv(app),
            &conversation_id,
            &tool_call_id,
            session_id.as_deref(),
            edited_arguments.as_deref(),
        )
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_file_changes(
    state: State<'_, AppState>,
    conversation_id: String,
) -> AppResult<Vec<AiFileChange>> {
    let (ai, vault) = (state.ai.clone(), state.vault.clone());
    blocking(move || ai.file_changes(&vault, &conversation_id)).await
}

/// `None` once the change was reverted or dropped.
#[tauri::command]
#[specta::specta]
pub async fn ai_file_change_diff(
    state: State<'_, AppState>,
    conversation_id: String,
    response_id: String,
    tool_call_id: String,
) -> AppResult<Option<AiFilePreview>> {
    let (ai, vault) = (state.ai.clone(), state.vault.clone());
    blocking(move || {
        ai.file_change_diff(
            &vault,
            SnapshotKey {
                conversation_id: &conversation_id,
                response_id: &response_id,
                tool_call_id: &tool_call_id,
            },
        )
    })
    .await
}

/// Null while the tab is not connected.
#[tauri::command]
#[specta::specta]
pub fn ai_session_server(app: AppHandle, session_id: Option<String>) -> Option<String> {
    hatoba_assistant::ai::session_server(&AppEnv(app), session_id.as_deref())
}

/// A file the call created is deleted, so the panel asks first. `restore`: Restore anyway, over
/// what the diff of the last revert showed, which the panel also asks about first.
#[tauri::command]
#[specta::specta]
pub async fn ai_file_revert(
    app: AppHandle,
    state: State<'_, AppState>,
    conversation_id: String,
    response_id: String,
    tool_call_id: String,
    session_id: Option<String>,
    restore: bool,
) -> AppResult<AiFileRevert> {
    state
        .ai
        .file_revert(
            &state.vault,
            &AppEnv(app),
            SnapshotKey {
                conversation_id: &conversation_id,
                response_id: &response_id,
                tool_call_id: &tool_call_id,
            },
            session_id.as_deref(),
            restore,
        )
        .await
}

/// It also says whether keeping the snapshot of a file change dropped older ones. `judged`: Auto
/// decided the call (it runs on the judge's verdict, or its approval card showed one), so the
/// result keeps the verdict.
#[tauri::command]
#[specta::specta]
pub async fn ai_tool_run(
    app: AppHandle,
    state: State<'_, AppState>,
    conversation_id: String,
    tool_call_id: String,
    session_id: Option<String>,
    edited_arguments: Option<String>,
    judged: bool,
) -> AppResult<AiToolRun> {
    state
        .ai
        .tool_run(
            &state.vault,
            &AppEnv(app),
            &conversation_id,
            &tool_call_id,
            session_id.as_deref(),
            edited_arguments.as_deref(),
            judged,
        )
        .await
}

/// `screen_tail` is the screen's last lines, which a `send_input` call shows the judge. Never fails
/// because the judge does: without a judge, or when it fails, the verdict asks and says why.
#[tauri::command]
#[specta::specta]
pub async fn ai_judge(
    state: State<'_, AppState>,
    conversation_id: String,
    tool_call_id: String,
    screen_tail: Option<String>,
) -> AppResult<AiAutoVerdict> {
    state
        .ai
        .judge(
            &state.vault,
            &conversation_id,
            &tool_call_id,
            screen_tail.as_deref(),
        )
        .await
}

/// Judges sample calls with `judge`, which need not be saved yet, or with the saved judge when it
/// is `None`. Fails only when the judge does not name a listed model.
#[tauri::command]
#[specta::specta]
pub async fn ai_judge_test(
    state: State<'_, AppState>,
    judge: Option<AiModelRef>,
) -> AppResult<Vec<AiJudgeSampleOutcome>> {
    state.ai.judge_test(&state.vault, judge).await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_stop(
    app: AppHandle,
    state: State<'_, AppState>,
    conversation_id: String,
) -> AppResult<()> {
    state
        .ai
        .stop(&state.vault, &AppEnv(app), &conversation_id)
        .await;
    Ok(())
}

/// `instructions`: what `/compact <instructions>` asks of the summary. `channel` hears of each
/// time its request goes again.
#[tauri::command]
#[specta::specta]
pub async fn ai_compact(
    app: AppHandle,
    state: State<'_, AppState>,
    conversation_id: String,
    context: AiTurnContext,
    instructions: Option<String>,
    channel: Channel<AiRetry>,
) -> AppResult<AiEntryView> {
    // The page may be gone; nothing then shows the wait.
    let on_retry = move |retry: AiRetry| {
        let _ = channel.send(retry);
    };
    state
        .ai
        .compact(
            &state.vault,
            &AppEnv(app),
            &conversation_id,
            &context,
            instructions.as_deref(),
            &on_retry,
        )
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_skill_commands(state: State<'_, AppState>) -> AppResult<Vec<AiSkillCommand>> {
    state
        .with_unlocked_blocking(|v| Ok(hatoba_assistant::ai::skill_commands(v)))
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_skill_text(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
) -> AppResult<String> {
    let version = AppEnv(app).app_version();
    state
        .with_unlocked_blocking(move |v| hatoba_assistant::ai::skill_text(v, &name, &version))
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_host_list(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    path: String,
) -> AppResult<AiHostListing> {
    if !state.is_unlocked() {
        return Err(AppError::locked());
    }
    let session = AppEnv(app).session(&session_id);
    Ok(hatoba_assistant::ai::mentions::list(session, &path).await)
}

#[tauri::command]
#[specta::specta]
pub async fn ai_host_read(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    path: String,
) -> AppResult<AiHostFile> {
    if !state.is_unlocked() {
        return Err(AppError::locked());
    }
    let session = AppEnv(app).session(&session_id);
    Ok(hatoba_assistant::ai::mentions::read(session, &path).await)
}

/// Nothing is stored.
#[tauri::command]
#[specta::specta]
pub async fn ai_side_question(
    app: AppHandle,
    state: State<'_, AppState>,
    input: AiSideQuestionInput,
    channel: Channel<AiSideEvent>,
) -> AppResult<AiSideAnswer> {
    // The page may be gone; the answer then has nowhere to go.
    let send = move |event: AiSideEvent| {
        let _ = channel.send(event);
    };
    state
        .ai
        .side_question(&state.vault, &AppEnv(app), input, &send)
        .await
}

/// Its turn goes on, and so does a newer side question.
#[tauri::command]
#[specta::specta]
pub async fn ai_side_stop(
    state: State<'_, AppState>,
    conversation_id: String,
    question_id: u32,
) -> AppResult<()> {
    state.ai.side_stop(&conversation_id, question_id);
    Ok(())
}

/// The message the user might send next, after the reply `reply_id`, asked with the context of
/// the turn that wrote it; `null` when there is none. Nothing is stored.
#[tauri::command]
#[specta::specta]
pub async fn ai_suggest_message(
    app: AppHandle,
    state: State<'_, AppState>,
    conversation_id: String,
    reply_id: String,
    context: AiTurnContext,
) -> AppResult<Option<String>> {
    state
        .ai
        .suggest_message(
            &state.vault,
            &AppEnv(app),
            &conversation_id,
            &reply_id,
            &context,
        )
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_suggest_stop(state: State<'_, AppState>, conversation_id: String) -> AppResult<()> {
    state.ai.suggestion_stop(&conversation_id);
    Ok(())
}

/// Replaces the title a new conversation took from its first message with one the quick model
/// writes, or without one the model of `context`; `null` when the title stays as it is.
#[tauri::command]
#[specta::specta]
pub async fn ai_conversation_generate_title(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    context: AiTurnContext,
) -> AppResult<Option<AiConversationView>> {
    state
        .ai
        .generate_title(&state.vault, &AppEnv(app), &id, &context)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_search(state: State<'_, AppState>, query: String) -> AppResult<Vec<AiSearchHit>> {
    let vault = state.vault.clone();
    blocking(move || hatoba_assistant::ai::search(&vault, &query)).await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_edit_resend(
    app: AppHandle,
    state: State<'_, AppState>,
    conversation_id: String,
    entry_id: String,
    text: String,
    context: AiTurnContext,
    channel: Channel<AiTurnEvent>,
) -> AppResult<AiSendStarted> {
    let sink: Arc<dyn EventSink> = Arc::new(TurnChannel(channel));
    let (started, task) = state
        .ai
        .edit_resend(
            &state.vault,
            Arc::new(AppEnv(app)),
            conversation_id,
            &entry_id,
            text,
            context,
            sink,
        )
        .await?;
    tauri::async_runtime::spawn(task);
    Ok(started)
}

/// Reads only paths of the window's last drop, each once (`crate::dropped`); with any other path,
/// nothing is read. The per-message total stays the panel's to check.
#[tauri::command]
#[specta::specta]
pub async fn ai_read_dropped_files(
    state: State<'_, AppState>,
    paths: Vec<String>,
) -> AppResult<Vec<DroppedFile>> {
    if !state.is_unlocked() {
        return Err(AppError::locked());
    }
    let paths = state.dropped.take(&paths).ok_or_else(|| {
        AppError::invalid("paths", "Only files dropped on the window can be read.")
    })?;
    let files: Vec<DroppedFile> =
        blocking(move || Ok(paths.iter().map(|p| dropped::read(p)).collect())).await?;
    tracing::info!(files = files.len(), "dropped files read");
    Ok(files)
}

#[cfg(test)]
mod tests {
    use hatoba_core::KdfParams;
    use hatoba_core::model::{AiEffort as CoreEffort, MAX_CUSTOM_INSTRUCTIONS_BYTES};

    use super::*;
    use crate::dto::{AiAuthHeader, AiChatgptStatus, AiProtocol, Clearable};

    const KEY: &str = "sk-test-NEVER-SHOWN-4242";

    fn vault() -> Vault {
        let mut vault = Vault::open_in_memory().unwrap();
        vault
            .create_with_params("correct horse battery staple", KdfParams::for_tests())
            .unwrap();
        vault
    }

    fn provider_input(id: Option<String>, api_key: Option<&str>) -> AiProviderInput {
        AiProviderInput {
            id,
            name: " Local ".into(),
            protocol: AiProtocol::Anthropic,
            base_url: "https://api.example.com".into(),
            api_key: api_key.map(str::to_owned),
            auth_header: AiAuthHeader::Authorization,
            models: vec![AiModel {
                id: " m1 ".into(),
                name: String::new(),
                context_window: Some(200_000),
                max_output_tokens: Some(0),
                efforts: Some(vec![AiEffort::Max, AiEffort::Low, AiEffort::Max]),
                adaptive_thinking: Some(true),
            }],
        }
    }

    #[test]
    fn provider_views_and_input_debug_never_show_the_key() {
        let mut v = vault();
        let input = provider_input(None, Some(KEY));
        assert!(!format!("{input:?}").contains(KEY));
        let view = save_provider(&mut v, &input, input.base_url.clone()).unwrap();
        assert!(view.has_api_key);
        assert_eq!(view.name, "Local");
        assert_eq!(view.models[0].id, "m1");
        assert_eq!(view.models[0].name, "m1");
        assert_eq!(view.models[0].max_output_tokens, None);
        assert_eq!(
            view.models[0].efforts,
            Some(vec![AiEffort::Low, AiEffort::Max])
        );
        assert_eq!(view.models[0].adaptive_thinking, Some(true));
        assert!(!serde_json::to_string(&view).unwrap().contains(KEY));

        let keep = provider_input(Some(view.id.clone()), None);
        assert!(!format!("{keep:?}").contains(KEY));
        let config = provider_config_for(&v, &keep).unwrap();
        assert_eq!(config.api_key.as_str(), KEY);
        assert!(!format!("{config:?}").contains(KEY));
        let kept = save_provider(&mut v, &keep, keep.base_url.clone()).unwrap();
        assert!(kept.has_api_key);
        let listed = v.ai_providers();
        assert_eq!(listed[0].1.api_key.as_str(), KEY);
        assert_eq!(shown_key(&listed[0].1.api_key).unwrap(), KEY);
        assert!(shown_key(&Zeroizing::new(String::new())).is_err());

        let clear = provider_input(Some(view.id.clone()), Some(""));
        assert!(
            !save_provider(&mut v, &clear, clear.base_url.clone())
                .unwrap()
                .has_api_key
        );
    }

    #[test]
    fn rows_a_list_left_unknown_show_and_send_what_models_dev_says() {
        let mut v = vault();
        let row = |id: &str| AiModel {
            id: id.into(),
            name: String::new(),
            context_window: None,
            max_output_tokens: None,
            efforts: None,
            adaptive_thinking: None,
        };
        let mut input = provider_input(None, None);
        input.models = vec![
            row("claude-opus-4-8"),
            AiModel {
                context_window: Some(500_000),
                efforts: Some(vec![AiEffort::Low]),
                ..row("anthropic/claude-sonnet-4.6")
            },
            row("house-model"),
        ];
        let view = save_provider(&mut v, &input, input.base_url.clone()).unwrap();
        let summary: Vec<_> = view
            .models
            .iter()
            .map(|m| {
                (
                    m.context_window,
                    m.max_output_tokens,
                    m.efforts.clone(),
                    m.adaptive_thinking,
                )
            })
            .collect();
        use AiEffort::{High, Low, Max, Medium, Xhigh};
        assert_eq!(
            summary,
            [
                (
                    Some(1_000_000),
                    Some(128_000),
                    Some(vec![Low, Medium, High, Xhigh, Max]),
                    Some(true)
                ),
                (Some(500_000), Some(128_000), Some(vec![Low]), Some(true)),
                (None, None, None, None),
            ]
        );

        let saved = find_provider(&v, &view.id).unwrap();
        assert_eq!(saved.models[0].context_window, None);
        let spec = model_spec(&saved, &saved.models[0]);
        assert_eq!(spec.context_window, Some(1_000_000));
        assert_eq!(spec.adaptive_thinking, Some(true));
        assert_eq!(spec.efforts.map(|e| e.len()), Some(5));

        let mut moved = input.clone();
        moved.id = Some(view.id.clone());
        moved.protocol = AiProtocol::ChatCompletions;
        moved.models = view.models.clone();
        let view = save_provider(&mut v, &moved, moved.base_url.clone()).unwrap();
        let summary: Vec<_> = view
            .models
            .iter()
            .map(|m| (m.context_window, m.efforts.clone(), m.adaptive_thinking))
            .collect();
        assert_eq!(
            summary,
            [
                (Some(1_000_000), None, None),
                (Some(500_000), Some(vec![Low]), None),
                (None, None, None),
            ]
        );
    }

    #[test]
    fn provider_models_must_have_unique_ids() {
        let mut v = vault();
        let mut input = provider_input(None, None);
        input.models.push(AiModel {
            id: "m1".into(),
            name: "again".into(),
            context_window: None,
            max_output_tokens: None,
            efforts: None,
            adaptive_thinking: None,
        });
        let err = save_provider(&mut v, &input, input.base_url.clone()).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("models"));
        input.models = vec![AiModel {
            id: "  ".into(),
            name: String::new(),
            context_window: None,
            max_output_tokens: None,
            efforts: None,
            adaptive_thinking: None,
        }];
        let err = save_provider(&mut v, &input, input.base_url.clone()).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("models"));
        input.models.clear();
        input.name = " ".into();
        let err = save_provider(&mut v, &input, input.base_url.clone()).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("name"));
    }

    #[test]
    fn search_views_and_input_debug_never_show_the_key() {
        let mut v = vault();
        let input = SearchProviderInput {
            id: None,
            kind: SearchKind::Brave,
            base_url: Some("https://ignored.example".into()),
            api_key: Some(KEY.into()),
        };
        assert!(!format!("{input:?}").contains(KEY));
        let view = save_search_provider(&mut v, &input, None).unwrap();
        assert!(view.has_api_key && view.base_url.is_none());
        assert!(!serde_json::to_string(&view).unwrap().contains(KEY));

        let keep = SearchProviderInput {
            id: Some(view.id.clone()),
            kind: SearchKind::Brave,
            base_url: None,
            api_key: None,
        };
        assert_eq!(search_config_for(&v, &keep).unwrap().api_key.as_str(), KEY);
        let switched = |kind| SearchProviderInput {
            id: Some(view.id.clone()),
            kind,
            base_url: None,
            api_key: None,
        };
        let err = save_search_provider(&mut v, &switched(SearchKind::Tavily), None).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("api_key"));
        let view = save_search_provider(
            &mut v,
            &switched(SearchKind::Searxng),
            Some("http://127.0.0.1:8888".into()),
        )
        .unwrap();
        assert!(!view.has_api_key);
        assert_eq!(view.base_url.as_deref(), Some("http://127.0.0.1:8888"));
        let stored = v.search_providers();
        assert_eq!(stored[0].1.kind, CoreSearchKind::Searxng);
        assert!(stored[0].1.api_key.is_empty());
    }

    fn patch(change: impl FnOnce(&mut AiSettingsPatch)) -> AiSettingsPatch {
        let mut patch = AiSettingsPatch::default();
        change(&mut patch);
        patch
    }

    fn model(provider_id: &str, model_id: &str) -> AiModelRef {
        AiModelRef {
            provider_id: provider_id.into(),
            model_id: model_id.into(),
        }
    }

    #[test]
    fn a_chatgpt_provider_keeps_its_account_and_shows_its_sign_in_here() {
        use hatoba_core::model::AiChatgptAccount;

        let mut v = vault();
        let id = v
            .put(
                None,
                Item::AiProvider(AiProvider {
                    name: "ChatGPT".into(),
                    protocol: CoreProtocol::Responses,
                    base_url: chatgpt::BASE_URL.into(),
                    chatgpt: Some(AiChatgptAccount {
                        client_id: "oaiapp_1".into(),
                        subject: "user-1".into(),
                        email: "user@example.com".into(),
                    }),
                    ..AiProvider::default()
                }),
            )
            .unwrap();
        let view = provider_view(&v, &id, &find_provider(&v, &id).unwrap());
        let account = view.chatgpt.unwrap();
        assert_eq!(account.email, "user@example.com");
        assert_eq!(account.status, AiChatgptStatus::SignedOut);

        let mut input = provider_input(Some(id.clone()), Some(KEY));
        input.name = "Work".into();
        input.base_url = "https://example.com".into();
        let saved = save_provider(&mut v, &input, input.base_url.clone()).unwrap();
        assert_eq!(saved.name, "Work");
        assert_eq!(saved.protocol, AiProtocol::Responses);
        assert_eq!(saved.base_url, chatgpt::BASE_URL);
        assert!(!saved.has_api_key);
        assert_eq!(saved.models.len(), 1);
        let stored = find_provider(&v, &id).unwrap();
        assert_eq!(stored.chatgpt.unwrap().client_id, "oaiapp_1");
        assert!(stored.api_key.is_empty());

        let config = provider_config_for(&v, &input).unwrap();
        assert!(config.is_chatgpt());
        assert!(config.api_key.is_empty());
        assert_eq!(config.base_url, chatgpt::BASE_URL);
    }

    #[test]
    fn deleting_providers_clears_the_settings_that_named_them() {
        let mut v = vault();
        let input = provider_input(None, Some(KEY));
        let provider = save_provider(&mut v, &input, input.base_url.clone()).unwrap();
        let search = save_search_provider(
            &mut v,
            &SearchProviderInput {
                id: None,
                kind: SearchKind::Tavily,
                base_url: None,
                api_key: Some(KEY.into()),
            },
            None,
        )
        .unwrap();
        let chosen = patch(|p| {
            p.default_model = Clearable::Set(model(&provider.id, "m1"));
            p.search_provider_id = Clearable::Set(search.id.clone());
        });
        assert!(save_ai_settings(&mut v, &chosen).unwrap());
        assert_eq!(
            v.settings().ai.default_model,
            Some(CoreRef {
                provider_id: provider.id.clone(),
                model_id: "m1".into()
            })
        );

        assert!(ai_settings_view(&v.settings().ai).builtin_skill_enabled);
        let off = patch(|p| p.builtin_skill_enabled = Some(false));
        save_ai_settings(&mut v, &off).unwrap();
        assert!(!v.settings().ai.builtin_skill_enabled);
        assert!(v.settings().ai.default_model.is_some());

        assert!(ai_settings_view(&v.settings().ai).send_terminal_screen);
        let quiet = patch(|p| p.send_terminal_screen = Some(false));
        save_ai_settings(&mut v, &quiet).unwrap();
        assert!(!ai_settings_view(&v.settings().ai).send_terminal_screen);
        assert!(!v.settings().ai.builtin_skill_enabled);

        assert!(ai_settings_view(&v.settings().ai).memory);
        let forgetful = patch(|p| p.memory = Some(false));
        save_ai_settings(&mut v, &forgetful).unwrap();
        assert!(!ai_settings_view(&v.settings().ai).memory);
        assert!(!v.settings().ai.send_terminal_screen);

        assert_eq!(ai_settings_view(&v.settings().ai).text_size, 13);
        save_ai_settings(&mut v, &patch(|p| p.text_size = Some(16))).unwrap();
        assert_eq!(v.settings().ai.text_size, 16);
        save_ai_settings(&mut v, &patch(|p| p.text_size = Some(99))).unwrap();
        assert_eq!(v.settings().ai.text_size, 24);
        save_ai_settings(&mut v, &patch(|p| p.text_size = Some(1))).unwrap();
        assert_eq!(v.settings().ai.text_size, 11);

        assert_eq!(ai_settings_view(&v.settings().ai).auto_compact_limit, None);
        let limit = |n: u64| patch(|p| p.auto_compact_limit = Clearable::Set(n));
        save_ai_settings(&mut v, &limit(200_000)).unwrap();
        assert_eq!(v.settings().ai.auto_compact_limit, Some(200_000));
        save_ai_settings(&mut v, &limit(1)).unwrap();
        assert_eq!(v.settings().ai.auto_compact_limit, Some(100_000));
        let auto = patch(|p| p.auto_compact_limit = Clearable::Clear);
        save_ai_settings(&mut v, &auto).unwrap();
        assert_eq!(v.settings().ai.auto_compact_limit, None);
        assert!(!v.settings().ai.memory);

        assert!(ai_settings_view(&v.settings().ai).native_search);
        let no_search = patch(|p| p.native_search = Some(false));
        save_ai_settings(&mut v, &no_search).unwrap();
        assert!(!ai_settings_view(&v.settings().ai).native_search);
        assert_eq!(
            v.settings().ai.search_provider_id.as_ref(),
            Some(&search.id)
        );

        let level = patch(|p| p.default_effort = Clearable::Set(AiEffort::Xhigh));
        save_ai_settings(&mut v, &level).unwrap();
        assert_eq!(v.settings().ai.default_effort, Some(CoreEffort::Xhigh));
        assert_eq!(
            ai_settings_view(&v.settings().ai).default_effort,
            Some(AiEffort::Xhigh)
        );
        let default = patch(|p| p.default_effort = Clearable::Clear);
        save_ai_settings(&mut v, &default).unwrap();
        assert_eq!(v.settings().ai.default_effort, None);

        let instructions = |text: &str| patch(|p| p.custom_instructions = Some(text.into()));
        let before = ai_settings_view(&v.settings().ai);
        save_ai_settings(
            &mut v,
            &instructions("Answer in English.\n<host> means the tab's host."),
        )
        .unwrap();
        assert_eq!(
            ai_settings_view(&v.settings().ai),
            AiSettingsView {
                custom_instructions: "Answer in English.\n<host> means the tab's host.".into(),
                ..before
            }
        );
        let text = format!("{}xy", "日".repeat(MAX_CUSTOM_INSTRUCTIONS_BYTES / 3));
        assert_eq!(text.len(), MAX_CUSTOM_INSTRUCTIONS_BYTES);
        save_ai_settings(&mut v, &instructions(&text)).unwrap();
        // Within the limit, but its JSON does not fit a synced item: refused only with sync on.
        let quotes = "\"".repeat(MAX_CUSTOM_INSTRUCTIONS_BYTES);
        save_ai_settings(&mut v, &instructions(&quotes)).unwrap();
        save_ai_settings(&mut v, &instructions(&text)).unwrap();
        let config = hatoba_core::sync::SyncConfig::Worker {
            url: "https://sync.example.workers.dev".into(),
            deployment: None,
        };
        v.set_sync_config(Some(&config)).unwrap();
        for refused in [format!("{text}z"), quotes] {
            let err = save_ai_settings(&mut v, &instructions(&refused)).unwrap_err();
            assert_eq!(err.field.as_deref(), Some("custom_instructions"));
            assert_eq!(v.settings().ai.custom_instructions, text);
        }
        v.set_sync_config(None).unwrap();

        delete_search_provider(&mut v, &search.id).unwrap();
        assert_eq!(v.settings().ai.search_provider_id, None);
        assert!(v.settings().ai.default_model.is_some());
        delete_provider(&mut v, &provider.id).unwrap();
        assert_eq!(v.settings().ai.default_model, None);
    }

    #[test]
    fn ai_settings_reject_new_references_to_nothing_but_keep_dangling_ones() {
        let mut v = vault();
        let missing = patch(|p| {
            p.default_model = Clearable::Set(model("0190a0a0-0000-7000-8000-000000000000", "m1"));
        });
        let err = save_ai_settings(&mut v, &missing).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("default_model"));
        let input = provider_input(None, None);
        let provider = save_provider(&mut v, &input, input.base_url.clone()).unwrap();
        let wrong_model = patch(|p| p.default_model = Clearable::Set(model(&provider.id, "m2")));
        assert!(save_ai_settings(&mut v, &wrong_model).is_err());
        let nope = patch(|p| p.search_provider_id = Clearable::Set("nope".into()));
        let err = save_ai_settings(&mut v, &nope).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("search_provider_id"));
        assert_eq!(v.settings().ai, AiSettings::default());

        let mut settings = v.settings();
        settings.ai.default_model = Some(CoreRef {
            provider_id: "elsewhere".into(),
            model_id: "m9".into(),
        });
        v.put(Some(SETTINGS_ID), Item::Settings(settings)).unwrap();
        let level = patch(|p| p.default_effort = Clearable::Set(AiEffort::High));
        assert!(save_ai_settings(&mut v, &level).unwrap());
        let dangling = patch(|p| p.default_model = Clearable::Set(model("elsewhere", "m9")));
        assert!(!save_ai_settings(&mut v, &dangling).unwrap());
        assert_eq!(
            v.settings().ai.default_model,
            Some(CoreRef {
                provider_id: "elsewhere".into(),
                model_id: "m9".into(),
            })
        );
    }

    #[test]
    fn a_save_from_a_stale_pane_keeps_the_fields_it_leaves_out() {
        let mut v = vault();
        let input = provider_input(None, None);
        let provider = save_provider(&mut v, &input, input.base_url.clone()).unwrap();
        let chosen = patch(|p| p.default_model = Clearable::Set(model(&provider.id, "m1")));
        save_ai_settings(&mut v, &chosen).unwrap();
        let shown = ai_settings_view(&v.settings().ai);
        let mut pulled = v.settings();
        pulled.ai.custom_instructions = "Answer in Japanese.".into();
        pulled.ai.builtin_skill_enabled = false;
        pulled.ai.send_terminal_screen = false;
        pulled.ai.memory = false;
        pulled.ai.judge_model = Some(CoreRef {
            provider_id: "elsewhere".into(),
            model_id: "jev-latest".into(),
        });
        v.put(Some(SETTINGS_ID), Item::Settings(pulled)).unwrap();

        assert_eq!(shown.default_effort, None);
        let level = patch(|p| p.default_effort = Clearable::Set(AiEffort::Low));
        assert!(save_ai_settings(&mut v, &level).unwrap());

        let ai = v.settings().ai;
        assert_eq!(ai.default_effort, Some(CoreEffort::Low));
        assert_eq!(ai.custom_instructions, "Answer in Japanese.");
        assert!(!ai.builtin_skill_enabled && !ai.send_terminal_screen && !ai.memory);
        assert_eq!(ai.default_model.map(|m| m.model_id), Some("m1".into()));
        assert_eq!(
            ai.judge_model.map(|m| m.model_id),
            Some("jev-latest".into())
        );
    }

    #[test]
    fn a_patch_that_changes_nothing_writes_nothing() {
        let mut v = vault();
        let before = v.settings();
        let shown = ai_settings_view(&before.ai);
        let same = patch(|p| {
            p.default_effort = shown
                .default_effort
                .map_or(Clearable::Clear, Clearable::Set);
            p.search_provider_id = Clearable::Clear;
            p.builtin_skill_enabled = Some(shown.builtin_skill_enabled);
            p.custom_instructions = Some(shown.custom_instructions.clone());
            p.send_terminal_screen = Some(shown.send_terminal_screen);
            p.memory = Some(shown.memory);
        });
        assert!(!save_ai_settings(&mut v, &same).unwrap());
        assert!(!save_ai_settings(&mut v, &AiSettingsPatch::default()).unwrap());
        assert_eq!(v.settings(), before);
    }

    #[test]
    fn a_patch_tells_a_field_left_out_from_one_cleared() {
        let read =
            |json: serde_json::Value| -> AiSettingsPatch { serde_json::from_value(json).unwrap() };
        let empty = read(serde_json::json!({}));
        assert_eq!(empty.default_model, Clearable::Keep);
        assert_eq!(empty.default_effort, Clearable::Keep);
        assert_eq!(empty.search_provider_id, Clearable::Keep);
        assert!(empty.builtin_skill_enabled.is_none() && empty.custom_instructions.is_none());
        assert!(empty.native_search.is_none());
        assert_eq!(empty.judge_model, Clearable::Keep);
        let cleared = read(serde_json::json!({
            "default_model": null,
            "default_effort": null,
            "search_provider_id": null,
            "judge_model": null,
        }));
        assert_eq!(cleared.default_model, Clearable::Clear);
        assert_eq!(cleared.default_effort, Clearable::Clear);
        assert_eq!(cleared.search_provider_id, Clearable::Clear);
        assert_eq!(cleared.judge_model, Clearable::Clear);
        let set = read(serde_json::json!({
            "default_model": {"provider_id": "p", "model_id": "m"},
            "default_effort": "high",
            "builtin_skill_enabled": false,
            "judge_model": {"provider_id": "j", "model_id": "jev-latest"},
        }));
        assert_eq!(set.default_model, Clearable::Set(model("p", "m")));
        assert_eq!(set.default_effort, Clearable::Set(AiEffort::High));
        assert_eq!(set.builtin_skill_enabled, Some(false));
        assert_eq!(set.search_provider_id, Clearable::Keep);
        assert_eq!(set.judge_model, Clearable::Set(model("j", "jev-latest")));
    }

    #[test]
    fn the_judge_must_name_a_listed_model_and_goes_with_its_provider() {
        let mut v = vault();
        let input = provider_input(None, Some(KEY));
        let chat = save_provider(&mut v, &input, input.base_url.clone()).unwrap();
        let mut jev = provider_input(None, Some(KEY));
        jev.name = "Jev".into();
        jev.protocol = AiProtocol::SystemOne;
        jev.base_url = "https://api.typesafe.ai/v1".into();
        jev.models = vec![AiModel {
            id: "jev-latest".into(),
            name: String::new(),
            context_window: None,
            max_output_tokens: None,
            efforts: None,
            adaptive_thinking: None,
        }];
        let jev = save_provider(&mut v, &jev, jev.base_url.clone()).unwrap();

        for (provider_id, model_id) in [("nope", "jev-latest"), (jev.id.as_str(), "jev-9")] {
            let missing = patch(|p| p.judge_model = Clearable::Set(model(provider_id, model_id)));
            let err = save_ai_settings(&mut v, &missing).unwrap_err();
            assert_eq!(err.field.as_deref(), Some("judge_model"));
        }
        assert_eq!(v.settings().ai.judge_model, None);
        let default = patch(|p| p.default_model = Clearable::Set(model(&jev.id, "jev-latest")));
        let err = save_ai_settings(&mut v, &default).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("default_model"));
        assert_eq!(v.settings().ai.default_model, None);
        for (provider_id, model_id) in [(jev.id.as_str(), "jev-latest"), (chat.id.as_str(), "m1")] {
            let chosen = patch(|p| p.judge_model = Clearable::Set(model(provider_id, model_id)));
            assert!(save_ai_settings(&mut v, &chosen).unwrap());
            assert_eq!(
                ai_settings_view(&v.settings().ai).judge_model,
                Some(model(provider_id, model_id))
            );
        }
        let level = patch(|p| p.default_effort = Clearable::Set(AiEffort::Low));
        assert!(save_ai_settings(&mut v, &level).unwrap());
        assert!(v.settings().ai.judge_model.is_some());
        assert!(save_ai_settings(&mut v, &patch(|p| p.judge_model = Clearable::Clear)).unwrap());
        assert_eq!(v.settings().ai.judge_model, None);

        let both = patch(|p| {
            p.default_model = Clearable::Set(model(&chat.id, "m1"));
            p.judge_model = Clearable::Set(model(&jev.id, "jev-latest"));
        });
        assert!(save_ai_settings(&mut v, &both).unwrap());
        delete_provider(&mut v, &jev.id).unwrap();
        let ai = v.settings().ai;
        assert_eq!(ai.judge_model, None);
        assert_eq!(
            ai.default_model.map(|m| m.provider_id),
            Some(chat.id.clone())
        );
        let same = patch(|p| p.judge_model = Clearable::Set(model(&chat.id, "m1")));
        assert!(save_ai_settings(&mut v, &same).unwrap());
        delete_provider(&mut v, &chat.id).unwrap();
        let ai = v.settings().ai;
        assert_eq!((ai.default_model, ai.judge_model), (None, None));
    }

    #[test]
    fn the_quick_model_must_chat_and_goes_with_its_provider() {
        let mut v = vault();
        let input = provider_input(None, Some(KEY));
        let chat = save_provider(&mut v, &input, input.base_url.clone()).unwrap();
        let mut judges = provider_input(None, Some(KEY));
        judges.protocol = AiProtocol::SystemOne;
        let judges = save_provider(&mut v, &judges, judges.base_url.clone()).unwrap();

        let refused = patch(|p| p.quick_model = Clearable::Set(model(&judges.id, "m1")));
        let err = save_ai_settings(&mut v, &refused).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("quick_model"));
        let chosen = patch(|p| p.quick_model = Clearable::Set(model(&chat.id, "m1")));
        assert!(save_ai_settings(&mut v, &chosen).unwrap());
        assert_eq!(
            ai_settings_view(&v.settings().ai).quick_model,
            Some(model(&chat.id, "m1"))
        );
        delete_provider(&mut v, &chat.id).unwrap();
        assert_eq!(v.settings().ai.quick_model, None);
    }

    #[test]
    fn conversations_rename_within_limits_and_pin() {
        let mut v = vault();
        let id = v
            .put(
                None,
                Item::AiConversation(AiConversation {
                    title: "first".into(),
                    ..AiConversation::default()
                }),
            )
            .unwrap();
        assert_eq!(
            rename_conversation(&mut v, &id, "  disk usage  ")
                .unwrap()
                .title,
            "disk usage"
        );
        assert_eq!(
            rename_conversation(&mut v, &id, "   ")
                .unwrap_err()
                .field
                .as_deref(),
            Some("title")
        );
        assert!(rename_conversation(&mut v, &id, &"x".repeat(201)).is_err());
        assert!(rename_conversation(&mut v, &id, &"字".repeat(200)).is_ok());
        assert!(
            update_conversation(&mut v, &id, |c| c.pinned = true)
                .unwrap()
                .pinned
        );
        assert_eq!(
            rename_conversation(&mut v, "0190a0a0-0000-7000-8000-000000000000", "t")
                .unwrap_err()
                .code,
            crate::error::ErrorCode::NotFound
        );
    }
}
