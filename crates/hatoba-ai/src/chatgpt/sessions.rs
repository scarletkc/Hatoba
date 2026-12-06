use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::oauth::{self, RefreshError};
use super::{Credentials, Endpoints, SessionStatus, now_ms, sign_in_needed};
use crate::error::AiError;

const REFRESH_MARGIN_MS: i64 = 5 * 60 * 1000;

pub trait CredentialStore: Send + Sync + 'static {
    fn load(&self, id: &str) -> Result<Option<Credentials>, AiError>;

    fn store(&self, id: &str, credentials: Option<&Credentials>) -> Result<(), AiError>;
}

/// A refresh that arrived while the store could not take it (the vault locked meanwhile). The
/// replacement refresh token is the only one that still works, so it is kept until the store
/// takes it, provided the session still holds the token it replaced.
struct Pending {
    replaced: Zeroizing<String>,
    next: Credentials,
}

struct Inner {
    http: RwLock<reqwest::Client>,
    endpoints: Endpoints,
    store: Arc<dyn CredentialStore>,
    /// One lock per session: refreshes, sign-ins and sign-outs of a session run one at a time.
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pending: Mutex<HashMap<String, Pending>>,
}

#[derive(Clone)]
pub struct Sessions(Arc<Inner>);

impl fmt::Debug for Sessions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sessions")
            .field("endpoints", &self.0.endpoints)
            .finish_non_exhaustive()
    }
}

impl PartialEq for Sessions {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Sessions {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatgptAuth {
    pub sessions: Sessions,
    pub id: String,
}

impl ChatgptAuth {
    pub async fn access_token(
        &self,
        failed: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Zeroizing<String>, AiError> {
        self.sessions.access_token(&self.id, failed, cancel).await
    }
}

fn guard<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn usable(credentials: &Credentials, failed: Option<&str>, now: i64) -> Option<Zeroizing<String>> {
    if credentials.ended()
        || !credentials.plan_enabled()
        || credentials.access_token.is_empty()
        || failed == Some(credentials.access_token.as_str())
    {
        return None;
    }
    let fresh = credentials.expires_at - now > REFRESH_MARGIN_MS;
    let too_early = credentials
        .refresh_after
        .is_some_and(|after| now < after && credentials.expires_at > now);
    (fresh || too_early).then(|| credentials.access_token.clone())
}

impl Sessions {
    #[must_use]
    pub fn new(
        http: reqwest::Client,
        endpoints: Endpoints,
        store: Arc<dyn CredentialStore>,
    ) -> Self {
        Self(Arc::new(Inner {
            http: RwLock::new(http),
            endpoints,
            store,
            locks: Mutex::default(),
            pending: Mutex::default(),
        }))
    }

    pub fn set_http(&self, http: reqwest::Client) {
        *self.0.http.write().unwrap_or_else(PoisonError::into_inner) = http;
    }

    #[must_use]
    pub fn endpoints(&self) -> &Endpoints {
        &self.0.endpoints
    }

    pub fn credentials(&self, id: &str) -> Result<Option<Credentials>, AiError> {
        self.0.load(id)
    }

    pub fn status(&self, id: &str) -> Result<SessionStatus, AiError> {
        Ok(self
            .0
            .load(id)?
            .map_or(SessionStatus::SignedOut, |c| c.status()))
    }

    fn lock_for(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(guard(&self.0.locks).entry(id.to_owned()).or_default())
    }

    /// With `failed`, the token a request was just refused with (401), a token other than that one:
    /// the session is refreshed unless another request did so meanwhile.
    ///
    /// A refresh runs to its end once sent, also when `cancel` fires (the caller just stops
    /// waiting), so the replacement refresh token is never lost.
    pub async fn access_token(
        &self,
        id: &str,
        failed: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Zeroizing<String>, AiError> {
        if !guard(&self.0.pending).contains_key(id)
            && let Some(credentials) = self.0.load(id)?
            && let Some(token) = usable(&credentials, failed, now_ms())
        {
            return Ok(token);
        }
        let lock = self.lock_for(id);
        let inner = Arc::clone(&self.0);
        let id = id.to_owned();
        let failed = failed.map(|f| Zeroizing::new(f.to_owned()));
        let task = tokio::spawn(async move {
            let _held = lock.lock_owned().await;
            inner.flush_pending(&id);
            let Some(credentials) = inner.load(&id)? else {
                return Err(AiError::SignIn(sign_in_needed(SessionStatus::SignedOut)));
            };
            let status = credentials.status();
            if status != SessionStatus::SignedIn {
                return Err(AiError::SignIn(sign_in_needed(status)));
            }
            let now = now_ms();
            if let Some(token) = usable(&credentials, failed.as_deref().map(String::as_str), now) {
                return Ok(token);
            }
            // Not cancellable: a refresh that was sent must be stored.
            let refreshed = oauth::refresh(
                &inner.http(),
                &inner.endpoints,
                &credentials,
                &CancellationToken::new(),
            )
            .await;
            match refreshed {
                Ok(next) => {
                    let token = next.access_token.clone();
                    inner.save_refreshed(&id, &credentials, next);
                    Ok(token)
                }
                Err(RefreshError::Ended(code)) => {
                    tracing::info!(code = %code, "ChatGPT session ended on refresh");
                    let _ = inner.store.store(&id, Some(&credentials.without_tokens()));
                    Err(AiError::SignIn(sign_in_needed(SessionStatus::Ended)))
                }
                Err(RefreshError::Failed(err)) => {
                    // A refresh ahead of expiry may fail; the current token still serves.
                    if failed.is_none() && credentials.expires_at > now {
                        Ok(credentials.access_token.clone())
                    } else {
                        Err(err)
                    }
                }
            }
        });
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(AiError::Cancelled),
            joined = task => joined.unwrap_or_else(|_| {
                Err(AiError::SignIn("Renewing the ChatGPT sign-in failed.".into()))
            }),
        }
    }

    pub async fn signed_in(&self, id: &str, credentials: &Credentials) -> Result<(), AiError> {
        let lock = self.lock_for(id);
        let _held = lock.lock().await;
        self.0.flush_pending(id);
        let replaced = self.0.load(id).ok().flatten();
        self.0.store.store(id, Some(credentials))?;
        guard(&self.0.pending).remove(id);
        if let Some(replaced) = replaced
            .filter(|r| !r.refresh_token.is_empty() && r.refresh_token != credentials.refresh_token)
        {
            self.0.revoke_later(replaced);
        }
        Ok(())
    }

    pub fn revoke_later(&self, credentials: Credentials) {
        self.0.revoke_later(credentials);
    }

    /// Removes the session from the store before revoking its refresh token, so no request uses it
    /// any more. The session is gone from this device either way.
    pub async fn sign_out(&self, id: &str, cancel: &CancellationToken) -> Result<bool, AiError> {
        let lock = self.lock_for(id);
        let credentials = {
            let _held = lock.lock().await;
            self.0.flush_pending(id);
            // A kept refresh comes first: its refresh token is the one that works.
            let credentials = self.0.load(id)?;
            self.0.store.store(id, None)?;
            guard(&self.0.pending).remove(id);
            credentials
        };
        Ok(match credentials {
            Some(credentials) => {
                oauth::revoke(&self.0.http(), &self.0.endpoints, &credentials, cancel).await
            }
            None => true,
        })
    }
}

impl Inner {
    fn http(&self) -> reqwest::Client {
        self.http
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn revoke_later(&self, credentials: Credentials) {
        let (http, endpoints) = (self.http(), self.endpoints.clone());
        tokio::spawn(async move {
            oauth::revoke(&http, &endpoints, &credentials, &CancellationToken::new()).await;
        });
    }

    fn load(&self, id: &str) -> Result<Option<Credentials>, AiError> {
        if let Some(pending) = guard(&self.pending).get(id) {
            return Ok(Some(pending.next.clone()));
        }
        self.store.load(id)
    }

    fn save_refreshed(&self, id: &str, previous: &Credentials, next: Credentials) {
        if self.store.store(id, Some(&next)).is_err() {
            guard(&self.pending).insert(
                id.to_owned(),
                Pending {
                    replaced: previous.refresh_token.clone(),
                    next,
                },
            );
        }
    }

    /// Called with the session's lock held.
    fn flush_pending(&self, id: &str) {
        let Some(pending) = guard(&self.pending).remove(id) else {
            return;
        };
        match self.store.load(id) {
            Ok(Some(current)) if current.refresh_token == pending.replaced => {
                if self.store.store(id, Some(&pending.next)).is_err() {
                    guard(&self.pending).insert(id.to_owned(), pending);
                }
            }
            // Signed out or signed in again meanwhile: the kept tokens are of no use.
            Ok(_) => self.revoke_later(pending.next),
            Err(_) => {
                guard(&self.pending).insert(id.to_owned(), pending);
            }
        }
    }
}
