use std::sync::Arc;

use hatoba_core::sync::deploy::{
    self as core_deploy, DatabasePlan, Deployment, Outcome, Step, StepFailure, StepStatus, Target,
    TokenInfo, UpgradeWorker, WorkerBundle, oauth,
};
use hatoba_core::sync::{
    SyncBackend, SyncConfig, WorkerBackend, WorkerDeployment, flows, save_session,
};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::deploy::bundle;
use crate::dto::{
    CloudflareAccount, DeployDatabaseAction, DeployOutcome, DeployPlan, DeployProgress,
    DeployStart, DeployTarget, SignInLink, SignInPageInput, UpgradeDefaults, UpgradePlan,
    UpgradeTarget, UpgradeWorkerAction,
};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::sign_in_page;
use crate::state::AppState;
use crate::sync::{self, Trigger, device_info};

fn deploy_error(e: hatoba_core::Error) -> AppError {
    match e {
        hatoba_core::Error::InvalidItem(field) => AppError::invalid(&field, "invalid name"),
        other => other.into(),
    }
}

fn target(input: DeployTarget) -> Target {
    Target {
        account_id: input.account_id.trim().to_owned(),
        worker_name: input.worker_name.trim().to_owned(),
        database_name: input.database_name.trim().to_owned(),
        subdomain: input
            .subdomain
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()),
    }
}

fn reporter(progress: &Channel<DeployProgress>) -> impl Fn(Step, StepStatus) + Send + Sync + '_ {
    move |s, status| {
        tracing::info!(step = s as u8, ?status, "deploy step");
        let _ = progress.send(DeployProgress {
            step: s.into(),
            status: status.into(),
        });
    }
}

fn step_failed(failure: StepFailure) -> AppError {
    // The error's text has the HTTP status and Cloudflare's code, never a body or token.
    tracing::warn!(
        step = failure.step as u8,
        code = failure.error.code(),
        "deploy step failed: {}",
        failure.error
    );
    deploy_error(failure.error)
}

/// The token crosses to Rust here once; every later call names the deployment by the returned
/// handle.
#[tauri::command]
#[specta::specta]
pub async fn deploy_start(
    state: State<'_, AppState>,
    api_token: String,
    account_id: Option<String>,
) -> AppResult<DeployStart> {
    let api_token = Zeroizing::new(api_token);
    state.check_unlocked()?;
    let bundle = bundle()?;
    let deployment = Deployment::new(&api_token, Arc::clone(&bundle)).map_err(deploy_error)?;
    let info = deployment
        .verify(account_id.as_deref())
        .await
        .map_err(deploy_error)?;
    tracing::info!(
        account_owned = info.account_owned,
        accounts = info.accounts.len(),
        "deploy: token checked"
    );
    let handle = state.deploy.start(deployment, || state.check_unlocked())?;
    Ok(started(handle, info, &bundle))
}

fn started(handle: String, info: TokenInfo, bundle: &WorkerBundle) -> DeployStart {
    DeployStart {
        handle,
        account_owned: info.account_owned,
        accounts: info
            .accounts
            .into_iter()
            .map(|a| CloudflareAccount {
                id: a.id,
                name: a.name,
            })
            .collect(),
        worker_name: bundle.name.clone(),
        database_name: bundle.d1.database_name.clone(),
    }
}

fn sign_in_cancelled() -> AppError {
    AppError::new(ErrorCode::Cancelled, "the sign-in was cancelled")
}

/// Opens Cloudflare's sign-in in the browser and waits until it comes back (at most 15 minutes)
/// or `cancel` ends the wait.
async fn sign_in(
    app: &AppHandle,
    cancel: &CancellationToken,
    page: &SignInPageInput,
    link: &Channel<SignInLink>,
) -> AppResult<oauth::Grant> {
    let sign_in = oauth::SignIn::start()
        .await
        .map_err(deploy_error)?
        .with_pages(sign_in_page::pages(page));
    // Cloudflare's address holds no secret, only the state and the PKCE challenge.
    sign_in_page::open(app, sign_in.url(), sign_in.url(), link);
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(sign_in_cancelled()),
        grant = sign_in.finish() => grant.map_err(|e| {
            tracing::info!(code = e.code(), "Cloudflare sign-in failed: {e}");
            deploy_error(e)
        }),
    }
}

/// Starts a deployment that acts as the user who signs in to Cloudflare in the browser. Ends
/// early when `deploy_sign_in_cancel` cancels it or the vault locks. `link` gets the sign-in's
/// address once its page is ready.
#[tauri::command]
#[specta::specta]
pub async fn deploy_sign_in(
    app: AppHandle,
    state: State<'_, AppState>,
    page: SignInPageInput,
    link: Channel<SignInLink>,
) -> AppResult<DeployStart> {
    // Registered before the check, so a lock either fails the check or cancels the sign-in.
    let cancel = state.deploy.sign_in_started();
    state.check_unlocked()?;
    let bundle = bundle()?;
    let grant = sign_in(&app, &cancel, &page, &link).await?;
    let mut deployment = Deployment::signed_in(grant, Arc::clone(&bundle)).map_err(deploy_error)?;
    let info = match deployment.verify(None).await {
        Ok(info) => info,
        Err(e) => {
            deployment.sign_out().await;
            return Err(deploy_error(e));
        }
    };
    tracing::info!(accounts = info.accounts.len(), "deploy: signed in");
    match state.deploy.start_signed_in(deployment, &cancel) {
        Ok(handle) => Ok(started(handle, info, &bundle)),
        Err(mut deployment) => {
            deployment.sign_out().await;
            Err(sign_in_cancelled())
        }
    }
}

/// Signs in again for a deployment whose sign-in Cloudflare no longer accepts, so its next step
/// continues where it stopped.
#[tauri::command]
#[specta::specta]
pub async fn deploy_sign_in_again(
    app: AppHandle,
    state: State<'_, AppState>,
    handle: String,
    page: SignInPageInput,
    link: Channel<SignInLink>,
) -> AppResult<()> {
    let cancel = state.deploy.sign_in_started();
    let deployment = state.deploy.get(&handle)?;
    let grant = sign_in(&app, &cancel, &page, &link).await?;
    // The deployment ended while the browser was open: nothing is left to use the sign-in.
    if cancel.is_cancelled() || state.deploy.get(&handle).is_err() {
        grant.revoke().await;
        return Err(sign_in_cancelled());
    }
    deployment
        .lock()
        .await
        .sign_in_again(grant)
        .map_err(deploy_error)
}

#[tauri::command]
#[specta::specta]
pub fn deploy_sign_in_cancel(state: State<'_, AppState>) {
    state.deploy.cancel_sign_in();
}

#[tauri::command]
#[specta::specta]
pub async fn deploy_inspect(
    state: State<'_, AppState>,
    handle: String,
    target: DeployTarget,
) -> AppResult<DeployPlan> {
    let deployment = state.deploy.get(&handle)?;
    let deployment = deployment.lock().await;
    let plan = deployment
        .inspect(&self::target(target))
        .await
        .map_err(deploy_error)?;
    let (database, database_name) = match plan.database {
        None => (None, None),
        Some(db) => {
            let action = match &db {
                DatabasePlan::Create { .. } => DeployDatabaseAction::Create,
                DatabasePlan::Use { .. } => DeployDatabaseAction::Use,
                DatabasePlan::Bound { .. } => DeployDatabaseAction::Bound,
            };
            (Some(action), Some(db.name().to_owned()))
        }
    };
    Ok(DeployPlan {
        subdomain: plan.subdomain,
        worker: plan.worker.into(),
        database,
        database_name,
        vault_url: plan.vault_url,
    })
}

/// Run it again after a failure to continue the deployment.
#[tauri::command]
#[specta::specta]
pub async fn deploy_run(
    state: State<'_, AppState>,
    handle: String,
    target: DeployTarget,
    progress: Channel<DeployProgress>,
) -> AppResult<DeployOutcome> {
    let deployment = state.deploy.get(&handle)?;
    let mut deployment = deployment.lock().await;
    let outcome = deployment
        .deploy(&self::target(target), &reporter(&progress))
        .await
        .map_err(step_failed)?;
    Ok(DeployOutcome {
        url: deployment
            .deployed()
            .map(|d| d.url.clone())
            .unwrap_or_default(),
        ready: outcome == Outcome::Ready,
    })
}

#[tauri::command]
#[specta::specta]
pub async fn deploy_check(
    app: AppHandle,
    state: State<'_, AppState>,
    handle: String,
) -> AppResult<bool> {
    let deployment = state.deploy.get(&handle)?;
    let deployment = deployment.lock().await;
    let ready = deployment.check_ready().await.map_err(deploy_error)?;
    if ready && deployment.is_upgrade() {
        upgraded(&app);
    }
    Ok(ready)
}

#[tauri::command]
#[specta::specta]
pub async fn deploy_cleanup(state: State<'_, AppState>, handle: String) -> AppResult<()> {
    let deployment = state.deploy.get(&handle)?;
    let mut deployment = deployment.lock().await;
    deployment.remove_created().await.map_err(|e| {
        tracing::warn!(code = e.code(), "deploy cleanup failed: {e}");
        deploy_error(e)
    })
}

#[tauri::command]
#[specta::specta]
pub fn deploy_cancel(state: State<'_, AppState>, handle: String) {
    state.deploy.end(&handle);
}

/// The master password step after a deployment: Flow A (§6.6) with the Worker URL and the
/// setup token from the deployment, then deletes the `SETUP_TOKEN` secret and ends the deployment.
#[tauri::command]
#[specta::specta]
pub async fn deploy_setup(
    app: AppHandle,
    state: State<'_, AppState>,
    handle: String,
    password: String,
) -> AppResult<()> {
    let _setup = state.sync.begin_setup()?;
    let deployment = state.deploy.get(&handle)?;
    let mut deployment = deployment.lock().await;
    let deployed = deployment
        .deployed()
        .cloned()
        .ok_or_else(|| AppError::internal("the Worker is not deployed yet"))?;
    let setup_token = Zeroizing::new(deployment.setup_token().unwrap_or_default().to_owned());
    let backend = WorkerBackend::new(&deployed.url)?;
    let result = flows::enable_sync(
        &state.vault,
        &backend,
        &password,
        Some(setup_token.as_str()),
        device_info(),
    )
    .await;
    // Once /v1/setup succeeded the secret is no longer needed, even if a later step failed.
    let initialized = match &result {
        Ok(_) => true,
        Err(_) => backend.health().await.is_ok_and(|info| info.initialized),
    };
    if initialized && let Err(e) = deployment.finish().await {
        // /v1/setup cannot change an initialized vault, so this does not fail the setup.
        tracing::warn!(
            code = e.code(),
            "could not delete the setup token secret: {e}"
        );
    }
    let session = result?;

    save_session(state.secrets.as_ref(), &session)?;
    state.vault().set_sync_config(Some(&SyncConfig::Worker {
        url: backend.base_url().to_owned(),
        deployment: Some(WorkerDeployment {
            account_id: deployed.account_id,
            worker_name: deployed.worker_name,
        }),
    }))?;
    state.sync.set_backend(Some(Arc::new(backend)));
    drop(deployment);
    state.deploy.end(&handle);
    sync::emit_status(&app);
    sync::trigger(&app, Trigger::Manual);
    Ok(())
}

/// The sync settings record no deployment: the app did not deploy this Worker, so an update treats
/// it like one deployed by hand (a Git integration may redeploy it).
#[tauri::command]
#[specta::specta]
pub async fn deploy_join(
    app: AppHandle,
    state: State<'_, AppState>,
    handle: String,
    target: DeployTarget,
    password: String,
) -> AppResult<()> {
    let _setup = state.sync.begin_setup()?;
    // As in `sync_join`: a lock or a disconnect while this waits ends it.
    let generation = state.sync.generation();
    let target = self::target(target);
    let url = {
        let deployment = state.deploy.get(&handle)?;
        let deployment = deployment.lock().await;
        deployment
            .vault_worker_url(&target)
            .await
            .map_err(deploy_error)?
    };
    let backend = WorkerBackend::new(&url)?;
    let config = SyncConfig::Worker {
        url: backend.base_url().to_owned(),
        deployment: None,
    };
    let secrets = state.secrets.as_ref();
    let joined = flows::join_remote_vault(
        &state.vault,
        &backend,
        &password,
        device_info(),
        &config,
        |session| {
            if state.sync.generation() != generation {
                return Err(hatoba_core::Error::Cancelled);
            }
            save_session(secrets, session)
        },
    )
    .await?;
    state.deploy.end(&handle);
    crate::commands::sync::joined_remote(
        &app,
        &state,
        Arc::new(backend),
        joined.rekeyed,
        generation,
    )
    .await;
    Ok(())
}

fn workers_dev_name(url: &str) -> Option<String> {
    let url = reqwest::Url::parse(url).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let mut labels = host.strip_suffix(".workers.dev")?.split('.');
    let (name, _subdomain) = (labels.next()?, labels.next()?);
    labels.next().is_none().then(|| name.to_owned())
}

fn configured_url_in(vault: &hatoba_core::Vault) -> AppResult<(String, Option<WorkerDeployment>)> {
    match vault.sync_config()? {
        Some(SyncConfig::Worker { url, deployment }) => Ok((url, deployment)),
        _ => Err(AppError::new(ErrorCode::Sync, "sync does not use a Worker")),
    }
}

fn configured_url(state: &AppState) -> AppResult<(String, Option<WorkerDeployment>)> {
    configured_url_in(&state.vault())
}

fn upgrade_target(state: &AppState, input: UpgradeTarget) -> AppResult<core_deploy::UpgradeTarget> {
    Ok(core_deploy::UpgradeTarget {
        account_id: input.account_id.trim().to_owned(),
        worker_name: input.worker_name.trim().to_owned(),
        url: configured_url(state)?.0,
    })
}

fn upgraded(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move { sync::recheck_worker(&app).await });
}

#[tauri::command]
#[specta::specta]
pub async fn deploy_upgrade_defaults(state: State<'_, AppState>) -> AppResult<UpgradeDefaults> {
    let (url, deployment) = state.vault_blocking(|v| configured_url_in(v)).await?;
    Ok(match deployment {
        Some(d) => UpgradeDefaults {
            url,
            account_id: Some(d.account_id),
            worker_name: Some(d.worker_name),
            deployed_by_app: true,
        },
        None => UpgradeDefaults {
            worker_name: workers_dev_name(&url),
            url,
            account_id: None,
            deployed_by_app: false,
        },
    })
}

#[tauri::command]
#[specta::specta]
pub async fn deploy_upgrade_inspect(
    state: State<'_, AppState>,
    handle: String,
    target: UpgradeTarget,
) -> AppResult<UpgradePlan> {
    let target = upgrade_target(&state, target)?;
    let deployment = state.deploy.get(&handle)?;
    let deployment = deployment.lock().await;
    let plan = deployment
        .inspect_upgrade(&target)
        .await
        .map_err(deploy_error)?;
    let (worker, database_name) = match plan.worker {
        UpgradeWorker::Ready { database_name, .. } => {
            (UpgradeWorkerAction::Upgrade, Some(database_name))
        }
        UpgradeWorker::Missing => (UpgradeWorkerAction::Missing, None),
        UpgradeWorker::Foreign => (UpgradeWorkerAction::Foreign, None),
        UpgradeWorker::NoVault => (UpgradeWorkerAction::NoVault, None),
        UpgradeWorker::Newer => (UpgradeWorkerAction::Newer, None),
    };
    Ok(UpgradePlan {
        worker,
        database_name,
        migrations: u32::try_from(plan.migrations).unwrap_or(u32::MAX),
        route: plan.route,
        version: plan.version,
        bundled: deployment.bundle().version.clone(),
    })
}

/// Run it again after a failure to continue the upgrade.
#[tauri::command]
#[specta::specta]
pub async fn deploy_upgrade(
    app: AppHandle,
    state: State<'_, AppState>,
    handle: String,
    target: UpgradeTarget,
    progress: Channel<DeployProgress>,
) -> AppResult<DeployOutcome> {
    let target = upgrade_target(&state, target)?;
    let deployment = state.deploy.get(&handle)?;
    let mut deployment = deployment.lock().await;
    let outcome = deployment
        .upgrade(&target, &reporter(&progress))
        .await
        .map_err(step_failed)?;
    let ready = outcome == Outcome::Ready;
    if ready {
        upgraded(&app);
    }
    Ok(DeployOutcome {
        url: target.url,
        ready,
    })
}

#[cfg(test)]
mod tests {
    use super::workers_dev_name;

    #[test]
    fn takes_the_worker_name_from_a_workers_dev_url() {
        assert_eq!(
            workers_dev_name("https://hatoba-sync.kc.workers.dev").as_deref(),
            Some("hatoba-sync")
        );
        assert_eq!(
            workers_dev_name("https://My-Sync.KC.workers.dev").as_deref(),
            Some("my-sync")
        );
        for other in [
            "https://sync.example.com",
            "https://kc.workers.dev",
            "https://a.b.kc.workers.dev",
            "not a url",
        ] {
            assert_eq!(workers_dev_name(other), None, "{other}");
        }
    }
}
