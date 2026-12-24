//! GET only, `http`/`https` only, no cookies, no credentials, at most 5 redirects followed by
//! hand, through the proxy the caller gives, else the system proxy when one is set. Redirects are
//! followed only on the host the call named: a redirect to another host ends the fetch with that
//! URL, so a fetch of it goes through approval like any other, and an allowed domain
//! cannot pass the call on to one that is not. Every hop is checked: an IP-literal host and
//! `localhost` directly, and a host name the client resolves itself through a resolver that
//! refuses names resolving to any non-public address. The connection uses exactly the addresses
//! the resolver checked, so DNS rebinding between the check and the connection is not possible.
//! A proxy resolves the names it is sent itself, so behind one the check of a name's addresses is
//! the proxy's to make; the names the resolver sees that no hop requests are the proxy's own,
//! which may well be local, and resolve unchecked.

mod extract;
mod parse;
mod table;

use std::collections::{HashSet, VecDeque};
use std::net::{IpAddr, Ipv4Addr};
use std::rc::Rc;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use markup5ever_rcdom::{Node, NodeData, RcDom};
use reqwest::StatusCode;
use reqwest::header::{ACCEPT, CONTENT_TYPE, LOCATION};
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use url::{Host, Url};

use super::text::document_text;
use crate::error::AiError;
use crate::net::{
    self, BLOCKED_MESSAGE, GuardedResolver, Lookup, is_blocked, refuse_blocked, system_lookup,
};

pub const MAX_FETCH_CHARS: usize = 30_000;
const MAX_DOWNLOAD_BYTES: usize = 5 * 1024 * 1024;
const FETCH_TIMEOUT: Duration = Duration::from_secs(90);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_REDIRECTS: usize = 5;
const MAX_DOM_DEPTH: usize = 2_000;
/// Characters of indentation a conversion may copy, which takes it 3 s at most. The highest of 275
/// real HTML files had 1.5 million; 5 MB of comments nested 20 deep have 450 million.
const MAX_INDENTATION: usize = 500_000_000;
/// The absolute URLs of one page's links and images together. Each repeats the page's base URL,
/// which can be megabytes long; 5 MB of nothing but short links stay below this at 100 bytes each.
const MAX_LINK_BYTES: usize = 50_000_000;
const MIN_MAIN_CHARS: usize = 500;
const MAX_TITLE_CHARS: usize = 300;
/// Stack of the thread that converts HTML (the converter recurses once per nesting level).
const CONVERT_STACK: usize = 64 * 1024 * 1024;
const MAX_CONVERSIONS: usize = 4;
/// How long a page waits for a conversion slot before it converts on its own thread anyway, so
/// conversions that never end slow the next pages down but never stop them.
const CONVERT_SLOT_WAIT: Duration = Duration::from_secs(5);
/// A page at the size limit converts within a few seconds. One built to be slow, such as a million
/// lines inside hundreds of nested lists, can take an hour.
const CONVERT_TIMEOUT: Duration = Duration::from_secs(20);
const CACHE_CAPACITY: usize = 8;
const CACHE_TTL: Duration = Duration::from_secs(300);
const ACCEPT_VALUE: &str = "text/html, application/xhtml+xml, text/markdown, text/plain, \
     application/json, application/xml;q=0.9, text/*;q=0.8";
const REDIRECT_BLOCKED: &str = "the URL redirected to an address on a loopback, private, \
     link-local or otherwise non-public network, which fetch_url does not fetch";

static CONVERT_SLOTS: LazyLock<Arc<Semaphore>> =
    LazyLock::new(|| Arc::new(Semaphore::new(MAX_CONVERSIONS)));
static FETCH_CACHE: LazyLock<FetchCache> = LazyLock::new(FetchCache::new);

/// Clears cached pages used for `fetch_url` paging (called on vault lock and proxy changes).
pub fn clear_fetch_cache() {
    FETCH_CACHE.clear();
}

type CacheKey = (String, bool, bool);

#[derive(Clone)]
struct CachedPage {
    url: String,
    content_type: String,
    title: Option<String>,
    part: Option<PagePart>,
    content: Arc<String>,
    truncated: bool,
    fetched_at: Instant,
}

struct FetchCache {
    entries: Mutex<VecDeque<(CacheKey, CachedPage)>>,
    ttl: Duration,
}

impl FetchCache {
    fn new() -> Self {
        Self::with_ttl(CACHE_TTL)
    }

    fn with_ttl(ttl: Duration) -> Self {
        Self {
            entries: Mutex::new(VecDeque::new()),
            ttl,
        }
    }

    fn get(&self, key: &CacheKey) -> Option<CachedPage> {
        let now = Instant::now();
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries.retain(|(_, entry)| now.saturating_duration_since(entry.fetched_at) <= self.ttl);
        let pos = entries.iter().position(|(k, _)| k == key)?;
        let (k, entry) = entries.remove(pos)?;
        let out = entry.clone();
        entries.push_back((k, entry));
        Some(out)
    }

    fn put(&self, key: CacheKey, entry: CachedPage) {
        let now = Instant::now();
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries
            .retain(|(k, e)| k != &key && now.saturating_duration_since(e.fetched_at) <= self.ttl);
        while entries.len() >= CACHE_CAPACITY {
            entries.pop_front();
        }
        entries.push_back((key, entry));
    }

    fn clear(&self) {
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

enum CacheSlot {
    Global,
    #[cfg(test)]
    Local(Arc<FetchCache>),
}

impl CacheSlot {
    fn as_ref(&self) -> &FetchCache {
        match self {
            Self::Global => &FETCH_CACHE,
            #[cfg(test)]
            Self::Local(cache) => cache,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchResult {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redirect: Option<String>,
    pub content_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<PagePart>,
    pub offset: u64,
    pub total_length: u64,
    pub content: String,
    pub truncated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PagePart {
    Main,
    Whole,
}

pub async fn fetch_url(
    url: &str,
    offset: u64,
    full_page: bool,
    proxy: Option<&reqwest::Proxy>,
    cancel: &CancellationToken,
) -> Result<FetchResult, AiError> {
    let fetcher = Fetcher {
        proxy: proxy.map_or(Proxy::System, |proxy| Proxy::At(Box::new(proxy.clone()))),
        ..Fetcher::public()
    };
    fetcher.fetch(url, offset, full_page, cancel).await
}

#[must_use]
pub fn format_fetch_result(r: &FetchResult) -> String {
    if let Some(to) = &r.redirect {
        return format!(
            "URL: {} | Redirects to another host: {to}\n\
             fetch_url follows redirects only on the host it was given. To read the page, call \
             fetch_url with that URL.\n",
            r.url
        );
    }
    let end = r.offset + r.content.chars().count() as u64;
    let mut out = format!(
        "URL: {} | Content type: {}{} | Characters {}-{} of {}{}\n",
        r.url,
        r.content_type,
        match r.part {
            Some(PagePart::Main) => " | Main content",
            Some(PagePart::Whole) => " | Whole page",
            None => "",
        },
        r.offset.min(r.total_length),
        end,
        r.total_length,
        if r.truncated {
            " (the page was longer than 5 MB and was cut)"
        } else {
            ""
        }
    );
    if let Some(title) = &r.title {
        out.push_str(&format!("Title: {title}\n"));
    }
    if r.part == Some(PagePart::Main) {
        out.push_str(
            "Navigation, sidebars and footers are left out. For the whole page, call fetch_url \
             with full_page true.\n",
        );
    }
    if end < r.total_length {
        // The whole page reads the same with full_page, which skips looking for main content.
        let whole = if r.part == Some(PagePart::Whole) {
            " and full_page true"
        } else {
            ""
        };
        out.push_str(&format!(
            "More content follows: call fetch_url again with offset {end}{whole} to read on.\n"
        ));
    } else if r.content.is_empty() {
        out.push_str("No content at this offset.\n");
    }
    out.push('\n');
    out.push_str(&r.content);
    out
}

/// `fetch_url` with an injectable address policy, resolver and proxy (tests use them to reach the
/// mock server on 127.0.0.1); [`fetch_url`] uses [`Fetcher::public`] with its proxy.
pub(crate) struct Fetcher {
    allowed: fn(IpAddr) -> bool,
    lookup: Lookup,
    max_bytes: usize,
    timeout: Duration,
    proxy: Proxy,
    cache: CacheSlot,
}

pub(crate) enum Proxy {
    System,
    #[cfg(test)]
    None,
    At(Box<reqwest::Proxy>),
}

enum Hop {
    Page(Fetched),
    Elsewhere { at: Url, to: Url },
}

struct Fetched {
    url: Url,
    media_type: String,
    charset: Option<String>,
    body: Vec<u8>,
    truncated: bool,
}

impl Fetcher {
    pub(crate) fn public() -> Self {
        Self {
            allowed: |ip| !is_blocked(ip),
            lookup: system_lookup(),
            max_bytes: MAX_DOWNLOAD_BYTES,
            timeout: FETCH_TIMEOUT,
            proxy: Proxy::System,
            cache: CacheSlot::Global,
        }
    }

    /// A fetcher that connects straight to the host, so the mock server is reached whatever
    /// proxy the environment sets.
    #[cfg(test)]
    pub(crate) fn for_tests(
        allowed: fn(IpAddr) -> bool,
        lookup: Lookup,
        max_bytes: usize,
        timeout: Duration,
    ) -> Self {
        Self {
            allowed,
            lookup,
            max_bytes,
            timeout,
            proxy: Proxy::None,
            cache: CacheSlot::Local(Arc::new(FetchCache::new())),
        }
    }

    /// The client of one fetch. `targets` are the host names its hops request, which the resolver
    /// holds to the policy.
    fn client(&self, targets: &Arc<Mutex<HashSet<String>>>) -> Result<reqwest::Client, AiError> {
        net::ensure_crypto_provider();
        let builder = match &self.proxy {
            Proxy::System => reqwest::Client::builder(),
            #[cfg(test)]
            Proxy::None => reqwest::Client::builder().no_proxy(),
            Proxy::At(proxy) => reqwest::Client::builder().proxy(proxy.as_ref().clone()),
        };
        builder
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            .dns_resolver(GuardedResolver {
                allowed: self.allowed,
                lookup: Arc::clone(&self.lookup),
                refusal: refuse_blocked,
                targets: Arc::clone(targets),
            })
            .connect_timeout(CONNECT_TIMEOUT)
            .user_agent(net::USER_AGENT)
            .build()
            .map_err(|_| AiError::Network("could not build the HTTP client".into()))
    }

    /// Refuses an IP-literal host outside the policy, and `localhost` when the policy refuses
    /// loopback, by its name, since behind a proxy the resolver never sees it. Other host names go
    /// through the resolver.
    fn check_host(&self, url: &Url, redirected: bool) -> Result<(), AiError> {
        let ip: IpAddr = match url.host() {
            Some(Host::Ipv4(ip)) => ip.into(),
            Some(Host::Ipv6(ip)) => ip.into(),
            Some(Host::Domain(name)) if is_localhost(name) => Ipv4Addr::LOCALHOST.into(),
            Some(Host::Domain(_)) => return Ok(()),
            None => return Err(AiError::InvalidUrl("the URL has no host".into())),
        };
        if (self.allowed)(ip) {
            Ok(())
        } else {
            Err(blocked(redirected))
        }
    }

    pub(crate) async fn fetch(
        &self,
        url: &str,
        offset: u64,
        full_page: bool,
        cancel: &CancellationToken,
    ) -> Result<FetchResult, AiError> {
        let url = parse_url(url)?;
        let custom_proxy = matches!(self.proxy, Proxy::At(_));
        let requested_key = (url.as_str().to_owned(), full_page, custom_proxy);
        // Only paging (`offset > 0`) reads from the cache: `offset == 0` always fetches fresh so
        // checking a page after a live change never sees stale content.
        if offset > 0 {
            self.check_host(&url, false)?;
            if let Some(cached) = self.cache.as_ref().get(&requested_key) {
                return Ok(FetchResult {
                    title: cached.title,
                    part: cached.part,
                    ..page(
                        cached.url,
                        cached.content_type,
                        &cached.content,
                        offset,
                        cached.truncated,
                    )
                });
            }
        }
        let targets = Arc::new(Mutex::new(HashSet::new()));
        let client = self.client(&targets)?;
        let hop = tokio::time::timeout(
            self.timeout,
            self.follow(&client, &targets, url.clone(), cancel),
        )
        .await
        .map_err(|_| AiError::Network("fetching the page timed out".into()))??;
        let fetched = match hop {
            Hop::Page(fetched) => fetched,
            Hop::Elsewhere { at, to } => {
                return Ok(FetchResult {
                    url: at.to_string(),
                    redirect: Some(to.to_string()),
                    ..FetchResult::default()
                });
            }
        };
        let is_html = matches!(
            fetched.media_type.as_str(),
            "text/html" | "application/xhtml+xml"
        );
        let text = decode(&fetched.body, fetched.charset.as_deref(), is_html);
        let (content, title, part) = if is_html {
            let converted = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(AiError::Cancelled),
                converted = html_to_markdown(text, fetched.url.clone(), full_page) => converted,
            };
            (converted.markdown, converted.title, Some(converted.part))
        } else {
            (text, None, None)
        };
        let final_url = fetched.url.to_string();
        let cached = CachedPage {
            url: final_url.clone(),
            content_type: fetched.media_type.clone(),
            title: title.clone(),
            part,
            content: Arc::new(content),
            truncated: fetched.truncated,
            fetched_at: Instant::now(),
        };
        let result = FetchResult {
            title,
            part,
            ..page(
                final_url,
                fetched.media_type,
                &cached.content,
                offset,
                fetched.truncated,
            )
        };
        let cache = self.cache.as_ref();
        let store = |target: &Url| {
            cache.put(
                (target.as_str().to_owned(), full_page, custom_proxy),
                cached.clone(),
            );
            // When default fetch falls back to whole-page HTML, `format_fetch_result` tells the
            // caller to continue with `full_page: true`; cache under both keys so paging hits.
            if !full_page && part == Some(PagePart::Whole) {
                cache.put(
                    (target.as_str().to_owned(), true, custom_proxy),
                    cached.clone(),
                );
            }
        };
        if fetched.url != url {
            store(&fetched.url);
        }
        store(&url);
        Ok(result)
    }

    async fn follow(
        &self,
        client: &reqwest::Client,
        targets: &Mutex<HashSet<String>>,
        mut url: Url,
        cancel: &CancellationToken,
    ) -> Result<Hop, AiError> {
        let host = url.host().map(|h| h.to_owned());
        let mut redirects = 0;
        loop {
            let redirected = redirects > 0;
            self.check_host(&url, redirected)?;
            if let Some(Host::Domain(name)) = url.host() {
                targets
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(name.to_ascii_lowercase());
            }
            let request = client.get(url.clone()).header(ACCEPT, ACCEPT_VALUE);
            let response = match net::send(request, cancel).await {
                Err(AiError::Blocked(_)) => return Err(blocked(redirected)),
                other => other?,
            };
            let status = response.status();
            if matches!(
                status,
                StatusCode::MOVED_PERMANENTLY
                    | StatusCode::FOUND
                    | StatusCode::SEE_OTHER
                    | StatusCode::TEMPORARY_REDIRECT
                    | StatusCode::PERMANENT_REDIRECT
            ) {
                if redirects == MAX_REDIRECTS {
                    return Err(AiError::Network("too many redirects (more than 5)".into()));
                }
                let location = response
                    .headers()
                    .get(LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| {
                        AiError::Protocol("a redirect without a usable Location header".into())
                    })?;
                let next = url
                    .join(location)
                    .map_err(|_| AiError::InvalidUrl("the redirect target is not a URL".into()))?;
                let next = parse_url(next.as_str())?;
                if next.host().map(|h| h.to_owned()) != host {
                    // Refused addresses still fail here, without a request.
                    self.check_host(&next, true)?;
                    return Ok(Hop::Elsewhere { at: url, to: next });
                }
                url = next;
                redirects += 1;
                continue;
            }
            if !status.is_success() {
                return Err(AiError::Http {
                    status: status.as_u16(),
                    message: status
                        .canonical_reason()
                        .unwrap_or("the server refused the request")
                        .to_owned(),
                });
            }
            let header = response
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            let (media_type, charset) = parse_content_type(header);
            if media_type.is_empty() {
                return Err(AiError::UnsupportedContentType(
                    "the server sent no content type".into(),
                ));
            }
            if !is_text_type(&media_type) {
                return Err(AiError::UnsupportedContentType(format!(
                    "{} (only text, HTML, JSON and XML are fetched)",
                    net::clean_message(&media_type)
                )));
            }
            let (body, truncated) = net::read_capped(response, self.max_bytes, cancel).await?;
            return Ok(Hop::Page(Fetched {
                url,
                media_type,
                charset,
                body,
                truncated,
            }));
        }
    }
}

/// `localhost` and its subdomains, which resolve to loopback (RFC 6761), with or without the
/// final dot.
fn is_localhost(name: &str) -> bool {
    let name = name.strip_suffix('.').unwrap_or(name).to_ascii_lowercase();
    name == "localhost" || name.ends_with(".localhost")
}

fn blocked(redirected: bool) -> AiError {
    AiError::Blocked(
        if redirected {
            REDIRECT_BLOCKED
        } else {
            BLOCKED_MESSAGE
        }
        .into(),
    )
}

fn parse_url(url: &str) -> Result<Url, AiError> {
    let mut url =
        Url::parse(url.trim()).map_err(|_| AiError::InvalidUrl("not a valid URL".into()))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(AiError::InvalidUrl(
            "only http and https URLs are fetched".into(),
        ));
    }
    if url.host().is_none() {
        return Err(AiError::InvalidUrl("the URL has no host".into()));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(AiError::InvalidUrl(
            "URLs with a user name or password are not fetched".into(),
        ));
    }
    url.set_fragment(None);
    Ok(url)
}

fn parse_content_type(header: &str) -> (String, Option<String>) {
    let mut parts = header.split(';');
    let media_type = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    let charset = parts.find_map(|p| {
        let (key, value) = p.split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case("charset")
            .then(|| value.trim().trim_matches('"').to_ascii_lowercase())
    });
    (media_type, charset)
}

fn is_text_type(media_type: &str) -> bool {
    media_type.starts_with("text/")
        || matches!(
            media_type,
            "application/json" | "application/xml" | "application/xhtml+xml"
        )
        || media_type.ends_with("+json")
        || media_type.ends_with("+xml")
}

fn sniff_meta_charset(body: &[u8]) -> Option<String> {
    let head = String::from_utf8_lossy(&body[..body.len().min(4096)]).to_ascii_lowercase();
    let at = head.find("charset=")? + "charset=".len();
    let label: String = head[at..]
        .trim_start_matches(['"', '\'', ' '])
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'))
        .collect();
    (!label.is_empty()).then_some(label)
}

fn decode(body: &[u8], charset: Option<&str>, html: bool) -> String {
    let label = charset
        .map(str::to_owned)
        .or_else(|| html.then(|| sniff_meta_charset(body)).flatten());
    let encoding = label
        .and_then(|l| encoding_rs::Encoding::for_label(l.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);
    let (text, _, _) = encoding.decode(body);
    text.into_owned()
}

struct Converted {
    markdown: String,
    title: Option<String>,
    part: PagePart,
}

async fn html_to_markdown(html: String, url: Url, full_page: bool) -> Converted {
    let permit = tokio::time::timeout(
        CONVERT_SLOT_WAIT,
        Arc::clone(&CONVERT_SLOTS).acquire_owned(),
    )
    .await
    .ok()
    .and_then(Result::ok);
    let html = Arc::new(html);
    let (tx, rx) = tokio::sync::oneshot::channel();
    let input = Arc::clone(&html);
    let spawned = std::thread::Builder::new()
        .name("hatoba-ai-html".into())
        .stack_size(CONVERT_STACK)
        .spawn(move || {
            let _permit = permit;
            let _ = tx.send(convert_html(&input, &url, full_page));
        });
    let converted = match spawned {
        Ok(_) => tokio::time::timeout(CONVERT_TIMEOUT, rx)
            .await
            .ok()
            .and_then(Result::ok),
        Err(_) => None,
    };
    // The thread could not start, the converter panicked, or the page takes too long: plain text
    // still serves the model.
    converted.unwrap_or_else(|| Converted {
        markdown: document_text(&html),
        title: None,
        part: PagePart::Whole,
    })
}

fn parse_html(html: &str) -> Option<Rc<Node>> {
    parse::parse::<RcDom>(html, true).map(|dom| dom.document)
}

fn convert_html(html: &str, url: &Url, full_page: bool) -> Converted {
    let as_text = |title| Converted {
        markdown: document_text(html),
        title,
        part: PagePart::Whole,
    };
    let converter = markdown_converter();
    let Some(tree) = parse_html(html) else {
        return as_text(None);
    };
    let title = page_title(&tree);
    let size = dom_size(&tree);
    if !size.is_convertible() {
        return as_text(title);
    }
    let base = base_url(&tree, url);
    let main = (!full_page && size.elements <= extract::MAX_ELEMENTS)
        .then(|| extract::main_content(html, url.as_str()))
        .flatten()
        .and_then(|main| parse_html(&main))
        .filter(|main| dom_size(main).is_convertible())
        .and_then(|main| {
            absolute_links(&main, &base);
            converter.convert(&main).ok()
        })
        .filter(|markdown| markdown.chars().count() >= MIN_MAIN_CHARS);
    let (markdown, part) = match main {
        Some(markdown) => (markdown, PagePart::Main),
        None => {
            absolute_links(&tree, &base);
            let markdown = converter
                .convert(&tree)
                .unwrap_or_else(|_| document_text(html));
            (markdown, PagePart::Whole)
        }
    };
    Converted {
        markdown,
        title,
        part,
    }
}

fn markdown_converter() -> htmd::HtmlToMarkdown {
    use htmd::element_handler::Handlers;

    htmd::HtmlToMarkdown::builder()
        .skip_tags(vec![
            "title", "script", "style", "noscript", "template", "svg", "canvas", "iframe",
            "object", "embed", "link", "meta",
        ])
        .add_handler(vec!["img"], |_: &dyn Handlers, element: &htmd::Element| {
            image(element.node).map(Into::into)
        })
        .add_handler(
            vec!["a"],
            |handlers: &dyn Handlers, element: &htmd::Element| Some(link(handlers, element)),
        )
        // htmd drops the line breaks that end the per-line `<span>`s highlighters wrap code in.
        .add_handler(vec!["pre"], |_: &dyn Handlers, element: &htmd::Element| {
            Some(code_block(element.node).into())
        })
        .add_handler(vec!["table"], table::table)
        .build()
}

/// Written here rather than by htmd for its destination; see [`destination`].
fn image(img: &htmd::node::Node<'_>) -> Option<String> {
    let src = img.attr("src")?;
    let alt = img
        .attr("alt")
        .map(|alt| one_line(&alt))
        .unwrap_or_default();
    // Inline `data:` images would flood the page with base64; keep their alt text only.
    if src.trim_start().starts_with("data:") {
        return Some(alt);
    }
    let alt = alt.replace('[', "\\[").replace(']', "\\]");
    Some(format!(
        "![{alt}]({})",
        destination(&src, img.attr("title").as_deref())
    ))
}

fn link(
    handlers: &dyn htmd::element_handler::Handlers,
    element: &htmd::Element,
) -> htmd::element_handler::HandlerResult {
    use htmd::element_handler::{Context, ContextKind};

    let Some(href) = element.node.attr("href") else {
        return handlers.walk_children(element.node, element.context);
    };
    let text = handlers.walk_children_content(
        element.node,
        Context {
            kind: ContextKind::Inline,
            ..element.context
        },
    );
    // One line: the blank line between a card link's blocks would end the link. Trailing
    // whitespace moves outside, as htmd 0.5 did, so the next word does not join the link.
    let after = if text.ends_with(char::is_whitespace) {
        " "
    } else {
        ""
    };
    let title = element.node.attr("title");
    format!(
        "[{}]({}){after}",
        one_line(&text),
        destination(&href, title.as_deref())
    )
    .into()
}

/// The URL as the page has it. The model copies URLs out of the Markdown verbatim, and the
/// backslashes htmd 0.6 puts before `&` and `\` would end up in the next URL it fetches.
fn destination(url: &str, title: Option<&str>) -> String {
    let mut out = if url.contains([' ', '(', ')']) {
        format!("<{url}>")
    } else {
        url.to_owned()
    };
    if let Some(title) = title.map(one_line).filter(|t| !t.is_empty()) {
        out.push_str(&format!(" \"{}\"", title.replace('"', "\\\"")));
    }
    out
}

fn one_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn code_block(pre: &htmd::node::Node<'_>) -> String {
    let mut text = String::new();
    let mut language = None;
    collect_code(pre, &mut text, &mut language);
    let code = text.strip_suffix('\n').unwrap_or(&text);
    let longest = code.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!(
        "\n\n{fence}{}\n{code}\n{fence}\n\n",
        language.unwrap_or_default()
    )
}

fn collect_code(node: &htmd::node::Node<'_>, text: &mut String, language: &mut Option<String>) {
    use htmd::node::NodeType;

    match node.node_type() {
        NodeType::Text => {
            if let Some(contents) = node.text() {
                text.push_str(&contents);
            }
        }
        NodeType::Element => {
            match node.tag_name() {
                Some("button" | "script" | "style" | "template") => return,
                Some("br") => text.push('\n'),
                _ => {}
            }
            if language.is_none() {
                *language = node.attr("class").and_then(|c| class_language(&c));
            }
            for child in node.children().iter() {
                collect_code(&child, text, language);
            }
        }
        _ => {}
    }
}

fn class_language(class: &str) -> Option<String> {
    class
        .split_whitespace()
        .find_map(|c| {
            c.strip_prefix("language-")
                .or_else(|| c.strip_prefix("lang-"))
        })
        .filter(|l| {
            !l.is_empty()
                && l.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '_' | '#' | '.'))
        })
        .map(str::to_owned)
}

#[derive(Default)]
struct DomSize {
    depth: usize,
    elements: usize,
    /// Roughly the characters of indentation htmd copies: it indents every line in a quote or a
    /// list item, and each element around that copies the result once more.
    indentation: usize,
}

impl DomSize {
    fn is_convertible(&self) -> bool {
        self.depth <= MAX_DOM_DEPTH && self.indentation <= MAX_INDENTATION
    }
}

fn dom_size(root: &Rc<Node>) -> DomSize {
    let mut size = DomSize::default();
    let mut stack = vec![(Rc::clone(root), 1usize, 0usize)];
    while let Some((node, depth, mut per_line)) = stack.pop() {
        size.depth = size.depth.max(depth);
        let lines = match &node.data {
            NodeData::Element { name, attrs, .. } => {
                size.elements += 1;
                let width = match &*name.local {
                    "blockquote" => 2,
                    "li" => 4,
                    // The item's number is as long as the one its list starts at.
                    "ol" => attribute(&node, "start").map_or(0, |start| start.len().min(10)),
                    _ => 0,
                };
                per_line += width * depth;
                // A block's text and the blank line after it; a URL can hold line breaks too.
                2 + attrs
                    .borrow()
                    .iter()
                    .map(|a| line_breaks(&a.value))
                    .sum::<usize>()
            }
            // Only those in a `<pre>` stay, but other pages are far from the limit anyway.
            NodeData::Text { contents } => line_breaks(&contents.borrow()),
            _ => 0,
        };
        size.indentation += lines * per_line;
        for child in node.children.borrow().iter() {
            stack.push((Rc::clone(child), depth + 1, per_line));
        }
    }
    size
}

fn line_breaks(text: &str) -> usize {
    text.bytes().filter(|b| *b == b'\n').count()
}

fn child_element(node: &Node, name: &str) -> Option<Rc<Node>> {
    node.children
        .borrow()
        .iter()
        .find(|c| matches!(&c.data, NodeData::Element { name: n, .. } if &*n.local == name))
        .cloned()
}

fn attribute(node: &Node, name: &str) -> Option<String> {
    let NodeData::Element { attrs, .. } = &node.data else {
        return None;
    };
    attrs
        .borrow()
        .iter()
        .find(|a| &*a.name.local == name)
        .map(|a| a.value.to_string())
}

fn head(root: &Node) -> Option<Rc<Node>> {
    let html = child_element(root, "html")?;
    child_element(&html, "head")
}

fn page_title(root: &Node) -> Option<String> {
    let head = head(root)?;
    let title = child_element(&head, "title")?;
    let mut text = String::new();
    for child in title.children.borrow().iter() {
        if let NodeData::Text { contents } = &child.data {
            text.push_str(&contents.borrow());
        }
    }
    let title: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_TITLE_CHARS)
        .collect();
    (!title.is_empty()).then_some(title)
}

fn base_url(root: &Node, url: &Url) -> Url {
    head(root)
        .and_then(|head| child_element(&head, "base"))
        .and_then(|base| attribute(&base, "href"))
        .and_then(|href| url.join(href.trim()).ok())
        .filter(|base| matches!(base.scheme(), "http" | "https"))
        .unwrap_or_else(|| url.clone())
}

/// Those past [`MAX_LINK_BYTES`] stay as the page has them.
fn absolute_links(root: &Rc<Node>, base: &Url) {
    let mut left = MAX_LINK_BYTES;
    let mut stack = vec![Rc::clone(root)];
    while let Some(node) = stack.pop() {
        if let NodeData::Element { name, attrs, .. } = &node.data {
            let key = match &*name.local {
                "a" => "href",
                "img" => "src",
                _ => "",
            };
            for attr in attrs
                .borrow_mut()
                .iter_mut()
                .filter(|a| !key.is_empty() && &*a.name.local == key)
            {
                if let Ok(absolute) = base.join(attr.value.trim()) {
                    let Some(rest) = left.checked_sub(absolute.as_str().len()) else {
                        return;
                    };
                    left = rest;
                    attr.value = absolute.as_str().into();
                }
            }
        }
        stack.extend(node.children.borrow().iter().rev().cloned());
    }
}

fn page(
    url: String,
    content_type: String,
    content: &str,
    offset: u64,
    truncated: bool,
) -> FetchResult {
    let total = content.chars().count();
    let start = usize::try_from(offset).unwrap_or(usize::MAX).min(total);
    let byte_start = content
        .char_indices()
        .nth(start)
        .map_or(content.len(), |(i, _)| i);
    let rest = &content[byte_start..];
    let byte_end = rest
        .char_indices()
        .nth(MAX_FETCH_CHARS)
        .map_or(rest.len(), |(i, _)| i);
    FetchResult {
        url,
        content_type,
        offset: start as u64,
        total_length: total as u64,
        content: rest[..byte_end].to_owned(),
        truncated,
        ..FetchResult::default()
    }
}

#[cfg(test)]
mod tests;
