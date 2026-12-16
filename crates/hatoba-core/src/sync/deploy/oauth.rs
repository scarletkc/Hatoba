//! Signing in to Cloudflare for a deployment (§6.7): the OAuth authorization code flow with PKCE
//! and a loopback redirect, as a public client without a secret.
//!
//! The authorization code and the PKCE verifier go only to the token endpoint, and the access
//! token only to the API base and the revoke endpoint. Nothing here logs them, a callback request
//! or a response body.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::Url;
use reqwest::header::CONTENT_TYPE;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::sync::http::{build_client, is_loopback_host, map_transport, read_body};

/// Hatoba's OAuth client in Cloudflare. It is public: a desktop app cannot keep a secret.
const CLIENT_ID: &str = "2905da1c900be6081db64adc87af0d7e";
/// What steps 2 to 8 need and nothing else. `workers-scripts.edit`, which Cloudflare's dashboard
/// offers as "Workers Edit", cannot create a Worker.
const SCOPE: &str = "workers-scripts.write d1.write";
/// Cloudflare accepts the registered redirect URI on any port of 127.0.0.1, but not `localhost`
/// and not another path.
const CALLBACK_PATH: &str = "/callback";
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const CALLBACK_READ_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_CALLBACK_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoints {
    pub authorize: String,
    pub token: String,
    pub revoke: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            authorize: "https://dash.cloudflare.com/oauth2/auth".into(),
            token: "https://dash.cloudflare.com/oauth2/token".into(),
            revoke: "https://dash.cloudflare.com/oauth2/revoke".into(),
        }
    }
}

/// The pages the browser shows when it comes back to Hatoba, as whole HTML documents.
#[derive(Clone, Debug)]
pub struct CallbackPages {
    /// Shown as the code arrives, before Hatoba exchanges it, so it reads right however that ends.
    pub finishing: String,
    pub cancelled: String,
    pub out_of_date: String,
    /// Cloudflare came back without a code.
    pub failed: String,
}

impl Default for CallbackPages {
    fn default() -> Self {
        Self {
            finishing: plain_page(
                "Continue in Hatoba",
                "Hatoba finishes the sign-in. You can close this tab.",
            ),
            cancelled: plain_page(
                "Sign-in cancelled",
                "You can close this tab and go back to Hatoba.",
            ),
            out_of_date: plain_page(
                "This sign-in page is out of date",
                "Go back to Hatoba and sign in again.",
            ),
            failed: plain_page(
                "Sign-in failed",
                "Cloudflare sent no sign-in code. Go back to Hatoba and try again.",
            ),
        }
    }
}

/// A sign-in that waits for the browser. Dropping it closes the callback port.
pub struct SignIn {
    listener: TcpListener,
    http: reqwest::Client,
    endpoints: Endpoints,
    url: String,
    redirect_uri: String,
    state: String,
    verifier: Zeroizing<String>,
    pages: Arc<CallbackPages>,
}

impl fmt::Debug for SignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignIn")
            .field("redirect_uri", &self.redirect_uri)
            .finish_non_exhaustive()
    }
}

/// The access token of a finished sign-in. Cloudflare ends it after an hour.
pub struct Grant {
    token: Zeroizing<String>,
    http: reqwest::Client,
    revoke: String,
}

impl fmt::Debug for Grant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Grant").finish_non_exhaustive()
    }
}

enum Callback {
    Code(Zeroizing<String>),
    /// The user chose not to allow Hatoba.
    Denied,
    Failed,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: Zeroizing<String>,
}

fn random_b64<const N: usize>() -> Result<Zeroizing<String>> {
    let bytes = Zeroizing::new(crate::crypto::random_bytes::<N>()?);
    Ok(Zeroizing::new(URL_SAFE_NO_PAD.encode(*bytes)))
}

fn form(pairs: &[(&str, &str)]) -> Zeroizing<String> {
    Zeroizing::new(
        url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(pairs)
            .finish(),
    )
}

async fn post_form(
    http: &reqwest::Client,
    url: &str,
    pairs: &[(&str, &str)],
) -> Result<(reqwest::StatusCode, Zeroizing<Vec<u8>>)> {
    let response = http
        .post(url)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(form(pairs).as_bytes().to_vec())
        .send()
        .await
        .map_err(|e| map_transport(&e))?;
    let (status, _, bytes) = read_body(response).await?;
    Ok((status, Zeroizing::new(bytes)))
}

impl SignIn {
    pub async fn start() -> Result<Self> {
        Self::start_at(Endpoints::default()).await
    }

    pub async fn start_at(endpoints: Endpoints) -> Result<Self> {
        let mut url = Url::parse(&endpoints.authorize)
            .map_err(|_| Error::InvalidUrl("invalid authorization URL".into()))?;
        let token = Url::parse(&endpoints.token)
            .map_err(|_| Error::InvalidUrl("invalid token URL".into()))?;
        let loopback = token.host_str().is_some_and(is_loopback_host);
        if token.scheme() != "https" && !(token.scheme() == "http" && loopback) {
            return Err(Error::InvalidUrl("token URL must be https".into()));
        }
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|_| Error::CloudflareSignIn)?;
        let port = listener
            .local_addr()
            .map_err(|_| Error::CloudflareSignIn)?
            .port();
        let redirect_uri = format!("http://127.0.0.1:{port}{CALLBACK_PATH}");
        let state = random_b64::<16>()?.to_string();
        let verifier = random_b64::<32>()?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", CLIENT_ID)
            .append_pair("redirect_uri", &redirect_uri)
            .append_pair("scope", SCOPE)
            .append_pair("state", &state)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256");
        Ok(Self {
            listener,
            http: build_client(loopback)?,
            endpoints,
            url: url.into(),
            redirect_uri,
            state,
            verifier,
            pages: Arc::default(),
        })
    }

    #[must_use]
    pub fn with_pages(mut self, pages: CallbackPages) -> Self {
        self.pages = Arc::new(pages);
        self
    }

    /// The page to open in the user's browser.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Waits for the browser to come back, for at most 15 minutes. `Error::Cancelled` means the
    /// user did not allow Hatoba.
    pub async fn finish(self) -> Result<Grant> {
        let callback = tokio::time::timeout(SIGN_IN_TIMEOUT, self.callback())
            .await
            .map_err(|_| Error::CloudflareSignIn)??;
        let code = match callback {
            Callback::Code(code) => code,
            Callback::Denied => return Err(Error::Cancelled),
            Callback::Failed => return Err(Error::CloudflareSignIn),
        };
        let (status, body) = post_form(
            &self.http,
            &self.endpoints.token,
            &[
                ("grant_type", "authorization_code"),
                ("client_id", CLIENT_ID),
                ("code", &code),
                ("code_verifier", &self.verifier),
                ("redirect_uri", &self.redirect_uri),
            ],
        )
        .await?;
        if !status.is_success() {
            return Err(Error::Cloudflare {
                status: status.as_u16(),
                code: None,
            });
        }
        let token = serde_json::from_slice::<TokenResponse>(&body)
            .ok()
            .map(|t| t.access_token)
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(|| Error::Protocol("unexpected Cloudflare token response".into()))?;
        Ok(Grant {
            token,
            http: self.http,
            revoke: self.endpoints.revoke,
        })
    }

    async fn callback(&self) -> Result<Callback> {
        let (sender, mut receiver) = mpsc::channel(1);
        let state: Arc<str> = Arc::from(self.state.as_str());
        let pages = &self.pages;
        let mut handlers = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                biased;
                Some(callback) = receiver.recv() => return Ok(callback),
                accepted = self.listener.accept() => {
                    let (stream, _) = accepted.map_err(|_| Error::CloudflareSignIn)?;
                    let (sender, state, pages) =
                        (sender.clone(), Arc::clone(&state), Arc::clone(pages));
                    // Browsers open spare connections that send nothing; each is read on its own.
                    handlers.spawn(async move {
                        if let Ok(Some(callback)) = tokio::time::timeout(
                            CALLBACK_READ_TIMEOUT,
                            serve_callback(stream, &state, &pages),
                        )
                        .await
                        {
                            let _ = sender.send(callback).await;
                        }
                    });
                }
            }
        }
    }
}

impl Grant {
    pub(super) fn token(&self) -> &str {
        &self.token
    }

    #[cfg(test)]
    pub(super) fn for_tests(access_token: &str, revoke: &str) -> Self {
        Self {
            token: Zeroizing::new(access_token.to_owned()),
            http: build_client(true).unwrap(),
            revoke: revoke.to_owned(),
        }
    }

    /// Asks Cloudflare to end the access token. Neither a failure nor an endpoint that goes on
    /// accepting a revoked token, as the D1 ones did, is followed up: the token is issued for an
    /// hour.
    pub async fn revoke(self) {
        let revoked = post_form(
            &self.http,
            &self.revoke,
            &[("token", &self.token), ("client_id", CLIENT_ID)],
        )
        .await;
        tracing::info!(
            status = revoked.ok().map(|(status, _)| status.as_u16()),
            "Cloudflare sign-in ended"
        );
    }
}

fn plain_page(title: &str, text: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title>\
         <style>body{{font-family:system-ui,sans-serif;max-width:32rem;margin:15vh auto;\
         padding:0 1rem;line-height:1.5}}</style></head>\
         <body><h1>{title}</h1><p>{text}</p></body></html>"
    )
}

/// The page holds only text and inline styles and pictures, so nothing else may load or run.
fn respond(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; img-src data:\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// `None` leaves the sign-in waiting: the request was not the callback of this sign-in.
async fn serve_callback(
    mut stream: TcpStream,
    state: &str,
    pages: &CallbackPages,
) -> Option<Callback> {
    let mut request = Zeroizing::new(Vec::new());
    let mut chunk = [0u8; 2048];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 || request.len() + read > MAX_CALLBACK_BYTES {
            return None;
        }
        request.extend_from_slice(&chunk[..read]);
    }
    let line = request.split(|b| *b == b'\n').next()?;
    let line = std::str::from_utf8(line).ok()?.trim_end();
    let mut parts = line.split(' ');
    let (method, target) = (parts.next()?, parts.next()?);
    let url = Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
    let param = |key: &str| {
        url.query_pairs()
            .find(|(k, _)| k == key)
            .map(|(_, v)| Zeroizing::new(v.into_owned()))
            .filter(|v| !v.is_empty())
    };
    let (answer, callback) = if method != "GET" || url.path() != CALLBACK_PATH {
        (
            respond(
                "404 Not Found",
                &plain_page("Not found", "Nothing is here."),
            ),
            None,
        )
    } else if param("state").as_deref().map(String::as_str) != Some(state) {
        (respond("400 Bad Request", &pages.out_of_date), None)
    } else if let Some(error) = param("error") {
        let denied = error.as_str() == "access_denied";
        (
            respond("200 OK", &pages.cancelled),
            Some(if denied {
                Callback::Denied
            } else {
                Callback::Failed
            }),
        )
    } else if let Some(code) = param("code") {
        (
            respond("200 OK", &pages.finishing),
            Some(Callback::Code(code)),
        )
    } else {
        (
            respond("400 Bad Request", &pages.failed),
            Some(Callback::Failed),
        )
    };
    let _ = stream.write_all(answer.as_bytes()).await;
    let _ = stream.shutdown().await;
    callback
}

#[cfg(test)]
mod tests {
    use wiremock::matchers::{body_string_contains, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    fn endpoints(server: &MockServer) -> Endpoints {
        Endpoints {
            authorize: format!("{}/oauth2/auth", server.uri()),
            token: format!("{}/oauth2/token", server.uri()),
            revoke: format!("{}/oauth2/revoke", server.uri()),
        }
    }

    fn query(sign_in: &SignIn, key: &str) -> String {
        Url::parse(sign_in.url())
            .unwrap()
            .query_pairs()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default()
    }

    /// What the browser does after the user answers Cloudflare's page.
    async fn come_back(redirect_uri: &str, query: &str) -> u16 {
        build_client(true)
            .unwrap()
            .get(format!("{redirect_uri}?{query}"))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    }

    #[tokio::test]
    async fn asks_for_a_code_with_pkce_on_a_loopback_port() {
        let server = MockServer::start().await;
        let sign_in = SignIn::start_at(endpoints(&server)).await.unwrap();
        assert!(sign_in.url().starts_with(&endpoints(&server).authorize));
        assert_eq!(query(&sign_in, "response_type"), "code");
        assert_eq!(query(&sign_in, "client_id"), CLIENT_ID);
        assert_eq!(query(&sign_in, "scope"), SCOPE);
        assert_eq!(query(&sign_in, "code_challenge_method"), "S256");
        assert_eq!(
            query(&sign_in, "code_challenge"),
            URL_SAFE_NO_PAD.encode(Sha256::digest(sign_in.verifier.as_bytes()))
        );
        let redirect = Url::parse(&query(&sign_in, "redirect_uri")).unwrap();
        assert_eq!(redirect.host_str(), Some("127.0.0.1"));
        assert_eq!(redirect.path(), CALLBACK_PATH);
        assert_eq!(
            redirect.port(),
            sign_in.listener.local_addr().ok().map(|a| a.port())
        );
    }

    #[tokio::test]
    async fn exchanges_the_code_and_revokes_the_token() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/oauth2/token"))
            .and(body_string_contains("grant_type=authorization_code"))
            .and(body_string_contains("code=the-code"))
            .and(body_string_contains("code_verifier="))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "access-1",
                "token_type": "bearer",
                "expires_in": 3600,
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/oauth2/revoke"))
            .and(body_string_contains("token=access-1"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;

        let sign_in = SignIn::start_at(endpoints(&server)).await.unwrap();
        let (redirect_uri, state) = (sign_in.redirect_uri.clone(), query(&sign_in, "state"));
        let browser = async {
            // A callback of another sign-in, or another page, leaves this one waiting.
            assert_eq!(come_back(&redirect_uri, "code=x&state=other").await, 400);
            assert_eq!(
                come_back(&redirect_uri.replace("/callback", "/"), "").await,
                404
            );
            come_back(&redirect_uri, &format!("code=the-code&state={state}")).await
        };
        let (status, grant) = tokio::join!(browser, sign_in.finish());
        assert_eq!(status, 200);
        let grant = grant.unwrap();
        assert_eq!(grant.token(), "access-1");
        assert!(!format!("{grant:?}").contains("access-1"));
        grant.revoke().await;
    }

    #[tokio::test]
    async fn a_refusal_cancels_and_other_answers_fail() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/oauth2/token"))
            .respond_with(
                ResponseTemplate::new(400)
                    .set_body_json(serde_json::json!({ "error": "invalid_grant" })),
            )
            .mount(&server)
            .await;

        for (answer, expected) in [
            ("error=access_denied", "cancelled"),
            ("error=server_error", "cloudflare_sign_in"),
            ("code=", "cloudflare_sign_in"),
            ("code=refused", "cloudflare"),
        ] {
            let sign_in = SignIn::start_at(endpoints(&server)).await.unwrap();
            let (redirect_uri, state) = (sign_in.redirect_uri.clone(), query(&sign_in, "state"));
            let answer = format!("{answer}&state={state}");
            let (_, finished) = tokio::join!(come_back(&redirect_uri, &answer), sign_in.finish());
            assert_eq!(finished.unwrap_err().code(), expected, "{answer}");
        }
    }

    #[tokio::test]
    async fn the_browser_gets_the_pages_hatoba_gave() {
        let server = MockServer::start().await;
        let pages = CallbackPages {
            finishing: "finishing".into(),
            cancelled: "cancelled".into(),
            out_of_date: "out of date".into(),
            failed: "failed".into(),
        };
        for (answer, page) in [
            ("code=c", "finishing"),
            ("error=access_denied", "cancelled"),
            ("code=", "failed"),
        ] {
            let sign_in = SignIn::start_at(endpoints(&server))
                .await
                .unwrap()
                .with_pages(pages.clone());
            let (redirect_uri, state) = (sign_in.redirect_uri.clone(), query(&sign_in, "state"));
            let browser = async {
                let get = |query: String| {
                    build_client(true)
                        .unwrap()
                        .get(format!("{redirect_uri}?{query}"))
                        .send()
                };
                let stale = get("code=c&state=other".into()).await.unwrap();
                assert_eq!(stale.text().await.unwrap(), "out of date");
                let response = get(format!("{answer}&state={state}")).await.unwrap();
                assert!(
                    response
                        .headers()
                        .get("content-security-policy")
                        .is_some_and(|csp| csp.to_str().unwrap().starts_with("default-src 'none'"))
                );
                response.text().await.unwrap()
            };
            let (body, _) = tokio::join!(browser, sign_in.finish());
            assert_eq!(body, page, "{answer}");
        }
    }

    #[tokio::test]
    async fn refuses_a_token_endpoint_without_tls() {
        let err = SignIn::start_at(Endpoints {
            token: "http://dash.cloudflare.com/oauth2/token".into(),
            ..Endpoints::default()
        })
        .await
        .unwrap_err();
        assert!(matches!(err, Error::InvalidUrl(_)));
    }
}
