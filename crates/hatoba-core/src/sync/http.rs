//! Shared HTTP plumbing for the Worker and D1 backends.
//!
//! TLS is rustls with the `ring` provider (the same crypto backend `russh` uses), installed once
//! per process. Neither backend ever logs a URL query, header or body.

use std::io::Read;
use std::sync::{Once, PoisonError, RwLock};
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::header::{ACCEPT_ENCODING, CONTENT_ENCODING, HeaderMap, HeaderValue, RETRY_AFTER};
use serde::Deserialize;

use crate::error::{Error, Result};

/// Per-read timeout so slow links can finish large pull pages while stalled transfers still fail.
pub(crate) const READ_TIMEOUT: Duration = Duration::from_secs(15);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Responses larger than this are refused (a hostile server must not exhaust memory).
pub(crate) const MAX_RESPONSE_BYTES: usize = 64 * 1024 * 1024;
/// A body that trickles in under [`READ_TIMEOUT`] per read would otherwise hold the sync round,
/// and everything waiting for it, forever. 34 minutes: `MAX_RESPONSE_BYTES` at 32 KiB/s, while a
/// full pull page is about 27 MB.
const BODY_DEADLINE: Duration = Duration::from_secs((MAX_RESPONSE_BYTES / (32 * 1024)) as u64);

static INSTALL_PROVIDER: Once = Once::new();

/// The proxy that clients built from now on use; `None` uses the system proxy.
static PROXY: RwLock<Option<reqwest::Proxy>> = RwLock::new(None);

/// Installs the process-wide rustls crypto provider (ring). Idempotent; harmless if another
/// component already installed one.
pub(crate) fn ensure_crypto_provider() {
    INSTALL_PROVIDER.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// Sets the proxy of sync and deploy requests; `None` uses the system proxy. Backends built
/// earlier keep the proxy they were built with.
pub fn set_proxy(proxy: Option<reqwest::Proxy>) {
    *PROXY.write().unwrap_or_else(PoisonError::into_inner) = proxy;
}

/// Loopback targets bypass any proxy.
pub(crate) fn build_client(loopback: bool) -> Result<reqwest::Client> {
    build_client_with_read_timeout(loopback, READ_TIMEOUT)
}

pub(crate) fn build_client_with_read_timeout(
    loopback: bool,
    read_timeout: Duration,
) -> Result<reqwest::Client> {
    ensure_crypto_provider();
    let mut defaults = HeaderMap::new();
    defaults.insert(ACCEPT_ENCODING, HeaderValue::from_static("gzip"));
    let mut builder = reqwest::Client::builder()
        .default_headers(defaults)
        .read_timeout(read_timeout)
        .connect_timeout(CONNECT_TIMEOUT)
        // Never follow redirects: they could carry the bearer token to another origin.
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("hatoba-core/", env!("CARGO_PKG_VERSION")));
    if loopback {
        builder = builder.no_proxy();
    } else if let Some(proxy) = PROXY.read().unwrap_or_else(PoisonError::into_inner).clone() {
        builder = builder.proxy(proxy);
    }
    builder
        .build()
        .map_err(|_| Error::Server("could not build the HTTP client".into()))
}

pub(crate) fn map_transport(err: &reqwest::Error) -> Error {
    if err.is_timeout() || err.is_connect() || err.is_request() {
        Error::Offline
    } else if err.is_builder() || err.is_redirect() {
        Error::Server("invalid request".into())
    } else {
        // Body read failures, TLS errors surfaced late, etc.: treat as unreachable.
        Error::Offline
    }
}

pub(crate) async fn read_body(resp: reqwest::Response) -> Result<(StatusCode, HeaderMap, Vec<u8>)> {
    read_body_within(resp, BODY_DEADLINE).await
}

async fn read_body_within(
    mut resp: reqwest::Response,
    deadline: Duration,
) -> Result<(StatusCode, HeaderMap, Vec<u8>)> {
    let status = resp.status();
    let headers = resp.headers().clone();
    let gzip = is_gzip(&headers)?;
    let body = tokio::time::timeout(deadline, async {
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|e| map_transport(&e))? {
            if chunk.len() > MAX_RESPONSE_BYTES - body.len() {
                return Err(Error::Protocol("response too large".into()));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    })
    .await
    .map_err(|_| Error::Offline)??;
    let body = if gzip && !body.is_empty() {
        // Inflating a full pull page is CPU work the runtime's threads should not wait on.
        tokio::task::spawn_blocking(move || gunzip_limited(&body, MAX_RESPONSE_BYTES))
            .await
            .map_err(|_| Error::Poisoned)??
    } else {
        body
    };
    Ok((status, headers, body))
}

fn is_gzip(headers: &HeaderMap) -> Result<bool> {
    let mut gzip = false;
    for value in headers.get_all(CONTENT_ENCODING) {
        let text = value
            .to_str()
            .map_err(|_| Error::Protocol("unsupported content encoding".into()))?;
        for token in text.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if token.eq_ignore_ascii_case("identity") {
                continue;
            }
            let gz = token.eq_ignore_ascii_case("gzip") || token.eq_ignore_ascii_case("x-gzip");
            if gz && !gzip {
                gzip = true;
                continue;
            }
            return Err(Error::Protocol("unsupported content encoding".into()));
        }
    }
    Ok(gzip)
}

fn gunzip_limited(body: &[u8], limit: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    flate2::read::MultiGzDecoder::new(body)
        .take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| Error::Protocol("invalid gzip response".into()))?;
    if data.len() > limit {
        return Err(Error::Protocol("response too large".into()));
    }
    Ok(data)
}

#[derive(Deserialize)]
struct ErrorBody {
    error: Option<String>,
}

/// The short machine code from an error body, sanitised so it is safe to log and display.
pub(crate) fn error_code(body: &[u8]) -> Option<String> {
    let parsed: ErrorBody = serde_json::from_slice(body).ok()?;
    let code = parsed.error?;
    let clean: String = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ' '))
        .take(64)
        .collect();
    (!clean.is_empty()).then_some(clean)
}

pub(crate) fn retry_after(headers: &HeaderMap) -> Option<u64> {
    headers.get(RETRY_AFTER)?.to_str().ok()?.trim().parse().ok()
}

pub(crate) fn is_loopback_host(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]" | "::1")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_codes_are_sanitised() {
        assert_eq!(
            error_code(br#"{"error":"not_initialized","message":"x"}"#).as_deref(),
            Some("not_initialized")
        );
        assert_eq!(error_code(br#"{"error":"a<b>\n"}"#).as_deref(), Some("ab"));
        assert_eq!(error_code(b"<html>").as_deref(), None);
        assert_eq!(error_code(br#"{"error":""}"#).as_deref(), None);
        let long = format!(r#"{{"error":"{}"}}"#, "x".repeat(500));
        assert_eq!(error_code(long.as_bytes()).unwrap().len(), 64);
    }

    #[test]
    fn loopback_detection() {
        for h in ["localhost", "127.0.0.1", "[::1]"] {
            assert!(is_loopback_host(h));
        }
        assert!(!is_loopback_host("example.com"));
        assert!(!is_loopback_host("127.0.0.1.evil.com"));
    }

    fn gzip_bytes(raw: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(raw).unwrap();
        enc.finish().unwrap()
    }

    #[tokio::test]
    async fn a_body_that_trickles_past_the_deadline_fails_as_offline() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut head = [0u8; 1024];
            let _ = socket.read(&mut head).await;
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n")
                .await;
            // One byte every 50 ms: each read beats the read timeout, the whole body does not.
            for _ in 0..20 {
                if socket.write_all(b"1\r\nx\r\n").await.is_err() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            let _ = socket.write_all(b"0\r\n\r\n").await;
        });

        let client = build_client_with_read_timeout(true, Duration::from_millis(500)).unwrap();
        let resp = client.get(format!("http://{addr}/")).send().await.unwrap();
        let result = read_body_within(resp, Duration::from_millis(300)).await;
        assert!(matches!(result, Err(Error::Offline)));
        server.abort();
    }

    #[test]
    fn content_encoding_parsing() {
        let with = |vals: &[&str]| {
            let mut map = HeaderMap::new();
            for v in vals {
                map.append(CONTENT_ENCODING, HeaderValue::from_str(v).unwrap());
            }
            is_gzip(&map)
        };
        assert!(!with(&[]).unwrap());
        assert!(!with(&["identity"]).unwrap());
        assert!(with(&["gzip"]).unwrap());
        assert!(with(&[" GZIP "]).unwrap());
        assert!(with(&["x-gzip"]).unwrap());
        assert!(with(&["identity, gzip"]).unwrap());
        assert!(matches!(with(&["br"]), Err(Error::Protocol(_))));
        assert!(matches!(with(&["gzip, br"]), Err(Error::Protocol(_))));
        assert!(matches!(with(&["gzip", "gzip"]), Err(Error::Protocol(_))));
    }

    #[test]
    fn gunzip_decodes_valid_streams_and_enforces_size_limit() {
        let payload = br#"{"items":[],"next_since":42,"has_more":false}"#;
        let compressed = gzip_bytes(payload);
        assert_eq!(gunzip_limited(&compressed, 1024).unwrap(), payload);

        // Concatenated multi-member gzip streams also decode cleanly.
        let mut multi = gzip_bytes(b"hello ");
        multi.extend_from_slice(&gzip_bytes(b"world"));
        assert_eq!(gunzip_limited(&multi, 1024).unwrap(), b"hello world");

        // Corrupt gzip is rejected as a protocol error.
        assert!(matches!(
            gunzip_limited(b"not-gzip", 1024),
            Err(Error::Protocol(_))
        ));

        // Highly compressible payload exceeding the limit is stopped before exhausting memory.
        let bomb = gzip_bytes(&vec![b'a'; 4096]);
        assert!(bomb.len() < 128);
        assert!(matches!(
            gunzip_limited(&bomb, 1024),
            Err(Error::Protocol(_))
        ));
        assert_eq!(gunzip_limited(&bomb, 4096).unwrap().len(), 4096);
    }
}
