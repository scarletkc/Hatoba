//! The loopback redirect of a sign-in in the browser, which the Cloudflare and ChatGPT sign-ins
//! share: the browser comes back to a port on 127.0.0.1, which answers it with a page of Hatoba's
//! and hands the sign-in what came back.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use reqwest::Url;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use zeroize::Zeroizing;

const CALLBACK_READ_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_CALLBACK_BYTES: usize = 16 * 1024;

/// The pages the browser shows when it comes back to Hatoba, as whole HTML documents.
#[derive(Clone, Debug)]
pub struct CallbackPages {
    /// Shown as the code arrives, before Hatoba exchanges it, so it reads right however that ends.
    pub finishing: String,
    pub cancelled: String,
    pub out_of_date: String,
    /// The service came back without a code.
    pub failed: String,
}

impl CallbackPages {
    /// The pages of a sign-in the app gives none, where `service` sends the code.
    #[must_use]
    pub fn plain(service: &str) -> Self {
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
                &format!("{service} sent no sign-in code. Go back to Hatoba and try again."),
            ),
        }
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
#[must_use]
pub fn respond(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; img-src data:\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// Answers the browser's connections to `listener` until `serve` reads the callback out of one,
/// given the sign-in's `state` and `pages`. Browsers open spare connections that send nothing, so
/// each is read on its own.
pub async fn wait_for_callback<C, F>(
    listener: &TcpListener,
    state: &str,
    pages: &Arc<CallbackPages>,
    serve: impl Fn(TcpStream, Arc<str>, Arc<CallbackPages>) -> F,
) -> std::io::Result<C>
where
    C: Send + 'static,
    F: Future<Output = Option<C>> + Send + 'static,
{
    let state: Arc<str> = Arc::from(state);
    let (sender, mut receiver) = mpsc::channel(1);
    let mut handlers = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            biased;
            Some(callback) = receiver.recv() => return Ok(callback),
            accepted = listener.accept() => {
                let (stream, _) = accepted?;
                let serving = serve(stream, Arc::clone(&state), Arc::clone(pages));
                let sender = sender.clone();
                handlers.spawn(async move {
                    if let Ok(Some(callback)) =
                        tokio::time::timeout(CALLBACK_READ_TIMEOUT, serving).await
                    {
                        let _ = sender.send(callback).await;
                    }
                });
            }
        }
    }
}

/// Reads the browser's request on `stream` and sends the answer: for a GET of `path`, the
/// response `answer` makes of the request's URL, with what the sign-in takes from it, and Not
/// Found for anything else. `None` leaves the sign-in waiting.
pub async fn serve<C>(
    mut stream: TcpStream,
    path: &str,
    answer: impl FnOnce(&Url) -> (String, Option<C>),
) -> Option<C> {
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
    let (response, callback) = if method != "GET" || url.path() != path {
        (
            respond(
                "404 Not Found",
                &plain_page("Not found", "Nothing is here."),
            ),
            None,
        )
    } else {
        answer(&url)
    };
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
    callback
}
