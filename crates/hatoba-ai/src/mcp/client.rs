use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use reqwest::header::{HeaderName, HeaderValue};
use rmcp::model::{
    CallToolRequest, CallToolRequestParams, CallToolResult, CancelledNotificationParam,
    ClientCapabilities, ClientConfig, ClientRequest, ContentBlock, CustomResult, ErrorData,
    GetPromptRequest, GetPromptRequestParams, Implementation, InitializeRequestParams,
    JsonRpcMessage, JsonRpcNotification, ListPromptsRequest, ListResourcesRequest,
    ListToolsRequest, PaginatedRequestParams, ProtocolVersion, ReadResourceRequest,
    ReadResourceRequestParams, ResourceContents, ServerNotification, ServerResult, Tool,
};
use rmcp::service::{
    ClientInitializeError, PeerRequestOptions, RunningService, RxJsonRpcMessage, TxJsonRpcMessage,
};
use rmcp::transport::async_rw::AsyncRwTransport;
use rmcp::transport::streamable_http_client::{
    StreamableHttpClientTransportConfig, StreamableHttpError,
};
use rmcp::transport::{StreamableHttpClientTransport, Transport};
use rmcp::{ClientHandler, Peer, RoleClient, ServiceError};
use serde_json::{Map, Value};
use tokio_util::sync::{CancellationToken, DropGuard};
use zeroize::Zeroizing;

use super::stdio::{self, ChildGuard, StderrTail};
use super::{
    McpError, McpPrompt, McpPromptArgument, McpResource, McpTool, McpToolResult,
    McpTransportConfig, ToolAnnotations,
};
use crate::error::AiError;
use crate::net::{clean_message, network_error};
use crate::tools::{BoundedText, MAX_MCP_RESULT_CHARS};

const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);
const EXIT_STATUS_WAIT: Duration = Duration::from_millis(500);
/// A process that a dead server left behind can hold its stderr open.
const LAST_STDERR_WAIT: Duration = Duration::from_millis(500);
const CANCEL_NOTICE_WAIT: Duration = Duration::from_secs(1);
/// A server that pages forever is refused.
const MAX_TOOL_PAGES: usize = 100;
const RESERVED_HEADERS: [&str; 9] = [
    "accept",
    "connection",
    "content-length",
    "content-type",
    "host",
    "last-event-id",
    "mcp-protocol-version",
    "mcp-session-id",
    "transfer-encoding",
];

struct Handler;

impl ClientHandler for Handler {
    fn get_info(&self) -> ClientConfig {
        // No sampling, elicitation or roots. Asks for the newest protocol version that
        // still has the `initialize` handshake; a server that speaks only older ones answers
        // with one of those.
        InitializeRequestParams::new(
            ClientCapabilities::default(),
            Implementation::new("Hatoba", env!("CARGO_PKG_VERSION")),
        )
        .with_protocol_version(ProtocolVersion::LATEST_WITH_INITIALIZE)
    }
}

/// The `list_changed` notifications a session has had since it last listed each kind. The
/// prompts and resources a server offers start set, as none are listed yet, and a failed listing
/// of them sets its flag again, so that the next asks again.
#[derive(Default)]
struct ListChanges {
    tools: AtomicBool,
    prompts: AtomicBool,
    resources: AtomicBool,
}

/// A transport that records `tools/list_changed`, `prompts/list_changed` and
/// `resources/list_changed` as the message is read. The SDK runs notification handlers in tasks
/// of their own, so one could set the flag only after the answer that followed the notification
/// was returned, and the next request would miss the change. Messages are read in order,
/// so here the flag is set before that answer is.
///
/// The SDK drops it when the session ends, whichever side ended it, which fires `_ended`.
struct Watched<T> {
    inner: T,
    changes: Arc<ListChanges>,
    _ended: DropGuard,
}

impl<T: Transport<RoleClient>> Transport<RoleClient> for Watched<T> {
    type Error = T::Error;

    fn name() -> Cow<'static, str> {
        T::name()
    }

    fn send(
        &mut self,
        item: TxJsonRpcMessage<RoleClient>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'static {
        self.inner.send(item)
    }

    async fn receive(&mut self) -> Option<RxJsonRpcMessage<RoleClient>> {
        let message = self.inner.receive().await;
        if let Some(JsonRpcMessage::Notification(JsonRpcNotification { notification, .. })) =
            &message
        {
            let flag = match notification {
                ServerNotification::ToolListChangedNotification(_) => Some(&self.changes.tools),
                ServerNotification::PromptListChangedNotification(_) => Some(&self.changes.prompts),
                ServerNotification::ResourceListChangedNotification(_) => {
                    Some(&self.changes.resources)
                }
                _ => None,
            };
            if let Some(flag) = flag {
                flag.store(true, Ordering::SeqCst);
            }
        }
        message
    }

    fn close(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.inner.close()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Stdio,
    /// `token`: the configuration sends an `Authorization` header (see [`http_error_message`]).
    Http {
        token: bool,
    },
}

/// Tokens that fire when the session is over, and when all of a stdio server's stderr is read.
struct Ended {
    session: CancellationToken,
    stderr: Option<CancellationToken>,
}

struct Inner {
    kind: Kind,
    /// Sends requests; cloned out of the service so calls need no lock.
    peer: Peer<RoleClient>,
    service: tokio::sync::Mutex<Option<RunningService<RoleClient, Handler>>>,
    child: tokio::sync::Mutex<Option<ChildGuard>>,
    changes: Arc<ListChanges>,
    stderr: StderrTail,
    ended: Ended,
    closed: AtomicBool,
    list_timeout: Duration,
}

/// Dropping the last clone closes the session and kills a stdio server's process tree;
/// [`Self::shutdown`] does the same gracefully and waits for it.
#[derive(Clone)]
pub struct McpConnection {
    inner: Arc<Inner>,
}

impl fmt::Debug for McpConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpConnection")
            .field("transport", &self.inner.kind)
            .field("closed", &self.is_closed())
            .finish()
    }
}

impl McpConnection {
    /// stdio: the command is looked up on `PATH` like a shell does (with `PATHEXT` on Windows, so
    /// `npx` finds `npx.cmd`, and with the `PATH` from `env` when it sets one). The child's stderr
    /// goes to an in-memory ring that is never logged.
    ///
    /// On failure a started child is killed and its stderr is lost; use
    /// [`Self::connect_with_stderr`] to keep it.
    pub async fn connect(
        cfg: &McpTransportConfig,
        http: &reqwest::Client,
        timeout: Duration,
    ) -> Result<Self, McpError> {
        Self::connect_with_stderr(cfg, http, timeout, StderrTail::new()).await
    }

    /// [`Self::connect`] that writes a stdio server's stderr into `stderr`, which the caller
    /// keeps, so the last lines can be shown when the start fails. Unused for HTTP.
    pub async fn connect_with_stderr(
        cfg: &McpTransportConfig,
        http: &reqwest::Client,
        timeout: Duration,
        stderr: StderrTail,
    ) -> Result<Self, McpError> {
        match cfg {
            McpTransportConfig::Stdio { command, args, env } => {
                connect_stdio(command, args, env, timeout, stderr).await
            }
            McpTransportConfig::Http { url, headers } => {
                connect_http(url, headers, http, timeout).await
            }
        }
    }

    fn new(
        kind: Kind,
        service: RunningService<RoleClient, Handler>,
        child: Option<ChildGuard>,
        changes: Arc<ListChanges>,
        stderr: StderrTail,
        ended: Ended,
        list_timeout: Duration,
    ) -> Self {
        let conn = Self {
            inner: Arc::new(Inner {
                kind,
                peer: service.peer().clone(),
                service: tokio::sync::Mutex::new(Some(service)),
                child: tokio::sync::Mutex::new(child),
                changes,
                stderr,
                ended,
                closed: AtomicBool::new(false),
                list_timeout,
            }),
        };
        // Whoever lists the prompts and resources first lists them all.
        if conn.offers_prompts() {
            conn.inner.changes.prompts.store(true, Ordering::SeqCst);
        }
        if conn.offers_resources() {
            conn.inner.changes.resources.store(true, Ordering::SeqCst);
        }
        conn
    }

    /// Clears [`Self::tools_changed`] (it stays set when the listing fails).
    pub async fn list_tools(&self) -> Result<Vec<McpTool>, McpError> {
        let was_changed = self.inner.changes.tools.swap(false, Ordering::SeqCst);
        let result = self.list_all_tools().await;
        if result.is_err() && was_changed {
            self.inner.changes.tools.store(true, Ordering::SeqCst);
        }
        result
    }

    async fn list_all_tools(&self) -> Result<Vec<McpTool>, McpError> {
        let mut tools = Vec::new();
        let request =
            |params| ClientRequest::ListToolsRequest(ListToolsRequest::with_param(params));
        let whole = self
            .read_pages("tools/list", request, |result| match result {
                ServerResult::ListToolsResult(page) => {
                    tools.extend(page.tools.into_iter().map(convert_tool));
                    Ok(page.next_cursor)
                }
                // A page the SDK could not parse, such as one with a tool that lacks its
                // `inputSchema`: the usable tools are kept.
                ServerResult::CustomResult(CustomResult(page)) => {
                    let Some(listed) = page.get("tools").and_then(Value::as_array) else {
                        return Err(McpError::Protocol(
                            "the answer to tools/list is not a tool list".into(),
                        ));
                    };
                    tools.extend(listed.iter().filter_map(tool_from_value));
                    Ok(page
                        .get("nextCursor")
                        .and_then(Value::as_str)
                        .map(str::to_owned))
                }
                _ => Err(McpError::Protocol(
                    "the answer to tools/list is not a tool list".into(),
                )),
            })
            .await?;
        if !whole {
            return Err(McpError::Protocol(format!(
                "the tool list has more than {MAX_TOOL_PAGES} pages"
            )));
        }
        Ok(tools)
    }

    /// Sends `request` for each page until one has no next cursor; `read` takes in a page's
    /// result and gives that cursor. `false` means it gave up after [`MAX_TOOL_PAGES`] pages.
    async fn read_pages(
        &self,
        method: &str,
        request: impl Fn(PaginatedRequestParams) -> ClientRequest,
        mut read: impl FnMut(ServerResult) -> Result<Option<String>, McpError>,
    ) -> Result<bool, McpError> {
        self.check_open()?;
        let mut cursor: Option<String> = None;
        let mut seen = HashSet::new();
        for _ in 0..MAX_TOOL_PAGES {
            let params = PaginatedRequestParams::default().with_cursor(cursor.take());
            let result = self
                .request(request(params), self.inner.list_timeout, None)
                .await?;
            match read(result)? {
                Some(next) if !next.is_empty() => {
                    if !seen.insert(next.clone()) {
                        return Err(McpError::Protocol(format!(
                            "the server repeated a {method} cursor"
                        )));
                    }
                    cursor = Some(next);
                }
                _ => return Ok(true),
            }
        }
        Ok(false)
    }

    /// A tool that ran and failed is `Ok` with `is_error`; `Err` means the call did not complete.
    /// When `cancel` fires or `timeout` passes, the server is sent `notifications/cancelled`; the
    /// session stays usable.
    pub async fn call_tool(
        &self,
        tool: &str,
        arguments: Map<String, Value>,
        cancel: &CancellationToken,
        timeout: Duration,
    ) -> Result<McpToolResult, McpError> {
        if cancel.is_cancelled() {
            return Err(McpError::Cancelled);
        }
        self.check_open()?;
        let params = CallToolRequestParams::new(tool.to_owned()).with_arguments(arguments);
        let request = ClientRequest::CallToolRequest(CallToolRequest::new(params));
        match self.request(request, timeout, Some(cancel)).await? {
            ServerResult::CallToolResult(result) => Ok(typed_tool_result(&result)),
            // A result with content blocks this SDK does not know arrives unparsed.
            ServerResult::CustomResult(CustomResult(value)) => Ok(tool_result(&value)),
            ServerResult::EmptyResult(_) => Ok(McpToolResult {
                is_error: false,
                content: String::new(),
            }),
            ServerResult::InputRequiredResult(_) => Err(McpError::Protocol(
                "the server asked for user input during the call, which Hatoba does not provide"
                    .into(),
            )),
            ServerResult::CreateTaskResult(_) => Err(McpError::Protocol(
                "the server turned the call into a background task, which Hatoba does not support"
                    .into(),
            )),
            _ => Err(McpError::Protocol(
                "the answer to tools/call is not a tool result".into(),
            )),
        }
    }

    #[must_use]
    pub fn offers_prompts(&self) -> bool {
        self.inner
            .peer
            .peer_info()
            .is_some_and(|info| info.capabilities.prompts.is_some())
    }

    #[must_use]
    pub fn offers_resources(&self) -> bool {
        self.inner
            .peer
            .peer_info()
            .is_some_and(|info| info.capabilities.resources.is_some())
    }

    /// Clears [`Self::prompts_changed`], or sets it when the listing fails, the first one included,
    /// so that the next asks again.
    pub async fn list_prompts(&self) -> Result<Vec<McpPrompt>, McpError> {
        self.inner.changes.prompts.store(false, Ordering::SeqCst);
        if !self.offers_prompts() {
            return Ok(Vec::new());
        }
        let result = self
            .list_pages("prompts/list", "prompts", |params| {
                ClientRequest::ListPromptsRequest(ListPromptsRequest::with_param(params))
            })
            .await
            .map(|items| items.iter().filter_map(prompt_from_value).collect());
        if result.is_err() {
            self.inner.changes.prompts.store(true, Ordering::SeqCst);
        }
        result
    }

    /// Resource templates are not listed. Clears [`Self::resources_changed`], or sets it when the
    /// listing fails, the first one included, so that the next asks again.
    pub async fn list_resources(&self) -> Result<Vec<McpResource>, McpError> {
        self.inner.changes.resources.store(false, Ordering::SeqCst);
        if !self.offers_resources() {
            return Ok(Vec::new());
        }
        let result = self
            .list_pages("resources/list", "resources", |params| {
                ClientRequest::ListResourcesRequest(ListResourcesRequest::with_param(params))
            })
            .await
            .map(|items| items.iter().filter_map(resource_from_value).collect());
        if result.is_err() {
            self.inner.changes.resources.store(true, Ordering::SeqCst);
        }
        result
    }

    /// The items under `key` of every page of a list request, read as JSON so that items this SDK
    /// cannot parse are not lost with their page.
    async fn list_pages(
        &self,
        method: &str,
        key: &str,
        request: impl Fn(PaginatedRequestParams) -> ClientRequest,
    ) -> Result<Vec<Value>, McpError> {
        let mut items = Vec::new();
        let whole = self
            .read_pages(method, request, |result| {
                let page = result_value(result);
                let Some(listed) = page.get(key).and_then(Value::as_array) else {
                    return Err(McpError::Protocol(format!(
                        "the answer to {method} is not a list"
                    )));
                };
                items.extend(listed.iter().cloned());
                Ok(page
                    .get("nextCursor")
                    .and_then(Value::as_str)
                    .map(str::to_owned))
            })
            .await?;
        if !whole {
            return Err(McpError::Protocol(format!(
                "the answer to {method} has more than {MAX_TOOL_PAGES} pages"
            )));
        }
        Ok(items)
    }

    pub async fn get_prompt(
        &self,
        name: &str,
        arguments: Map<String, Value>,
        timeout: Duration,
    ) -> Result<String, McpError> {
        self.check_open()?;
        let mut params = GetPromptRequestParams::new(name);
        if !arguments.is_empty() {
            params = params.with_arguments(arguments);
        }
        let request = ClientRequest::GetPromptRequest(GetPromptRequest::new(params));
        let answer = result_value(self.request(request, timeout, None).await?);
        prompt_text(&answer)
            .ok_or_else(|| McpError::Protocol("the answer to prompts/get has no messages".into()))
    }

    pub async fn read_resource(&self, uri: &str, timeout: Duration) -> Result<String, McpError> {
        self.check_open()?;
        let request = ClientRequest::ReadResourceRequest(ReadResourceRequest::new(
            ReadResourceRequestParams::new(uri),
        ));
        let answer = result_value(self.request(request, timeout, None).await?);
        resource_text(&answer)
    }

    async fn request(
        &self,
        request: ClientRequest,
        timeout: Duration,
        cancel: Option<&CancellationToken>,
    ) -> Result<ServerResult, McpError> {
        let peer = &self.inner.peer;
        let handle = peer
            .send_request_with_option(request, PeerRequestOptions::with_timeout(timeout))
            .await
            .map_err(|e| self.service_error(e))?;
        let id = handle.id.clone();
        let response = match cancel {
            Some(cancel) => {
                tokio::select! {
                    biased;
                    () = cancel.cancelled() => {
                        let notice = CancelledNotificationParam::new(
                            Some(id),
                            Some("cancelled by the user".into()),
                        );
                        let _ = tokio::time::timeout(
                            CANCEL_NOTICE_WAIT,
                            peer.notify_cancelled(notice),
                        )
                        .await;
                        return Err(McpError::Cancelled);
                    }
                    response = handle.await_response() => response,
                }
            }
            None => handle.await_response().await,
        };
        response.map_err(|e| self.service_error(e))
    }

    fn check_open(&self) -> Result<(), McpError> {
        if self.is_closed() {
            Err(McpError::Closed)
        } else {
            Ok(())
        }
    }

    fn service_error(&self, err: ServiceError) -> McpError {
        match err {
            ServiceError::McpError(data) => McpError::Server(server_message(&data)),
            ServiceError::Timeout { .. } => McpError::Timeout,
            ServiceError::Cancelled { .. } => McpError::Cancelled,
            ServiceError::TransportClosed => McpError::Closed,
            // A stdio write fails only when the child's stdin is gone.
            ServiceError::TransportSend(_) if self.inner.kind == Kind::Stdio => McpError::Closed,
            ServiceError::TransportSend(e) => McpError::Connect(describe(
                e.error.as_ref(),
                self.inner.kind == Kind::Http { token: true },
            )),
            ServiceError::UnexpectedResponse => {
                McpError::Protocol("the answer does not match the request".into())
            }
            _ => McpError::Protocol("the request failed".into()),
        }
    }

    #[must_use]
    pub fn tools_changed(&self) -> bool {
        self.inner.changes.tools.load(Ordering::SeqCst)
    }

    #[must_use]
    pub fn prompts_changed(&self) -> bool {
        self.inner.changes.prompts.load(Ordering::SeqCst)
    }

    #[must_use]
    pub fn resources_changed(&self) -> bool {
        self.inner.changes.resources.load(Ordering::SeqCst)
    }

    /// They stay in memory only and must not be logged.
    #[must_use]
    pub fn stderr_tail(&self) -> Vec<String> {
        self.inner.stderr.lines()
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.inner.closed.load(Ordering::SeqCst) || self.inner.peer.is_transport_closed()
    }

    /// Completes when the session is over: a stdio server closed its output, as by exiting, or the
    /// connection was shut down or dropped. The last lines of stderr are in [`Self::stderr_tail`]
    /// by then. An `http` session outlives its event streams, so it ends only from this side.
    ///
    /// It holds no reference to the connection, so waiting for it does not keep the server alive.
    pub fn ended(&self) -> impl Future<Output = ()> + Send + use<> {
        let session = self.inner.ended.session.clone();
        let stderr = self.inner.ended.stderr.clone();
        async move {
            session.cancelled().await;
            if let Some(stderr) = stderr {
                let _ = tokio::time::timeout(LAST_STDERR_WAIT, stderr.cancelled()).await;
            }
        }
    }

    pub async fn shutdown(&self) {
        self.inner.closed.store(true, Ordering::SeqCst);
        let service = self.inner.service.lock().await.take();
        if let Some(mut service) = service {
            let _ = service.close_with_timeout(SHUTDOWN_GRACE).await;
        }
        let child = self.inner.child.lock().await.take();
        if let Some(mut child) = child {
            child.stop(SHUTDOWN_GRACE).await;
        }
    }
}

async fn connect_stdio(
    command: &str,
    args: &[String],
    env: &[(String, Zeroizing<String>)],
    timeout: Duration,
    stderr: StderrTail,
) -> Result<McpConnection, McpError> {
    let program = stdio::find_command(command, env)?;
    let stdio::Spawned {
        mut child,
        stdin,
        stdout,
        stderr: child_stderr,
    } = stdio::spawn(&program, args, env)?;
    let ended = Ended {
        session: CancellationToken::new(),
        stderr: child_stderr.map(|pipe| stdio::capture_stderr(pipe, stderr.clone())),
    };
    let changes = Arc::new(ListChanges::default());
    let transport = Watched {
        inner: AsyncRwTransport::new_client(stdout, stdin),
        changes: changes.clone(),
        _ended: ended.session.clone().drop_guard(),
    };
    let started = tokio::time::timeout(timeout, rmcp::serve_client(Handler, transport)).await;
    match started {
        Ok(Ok(service)) => Ok(McpConnection::new(
            Kind::Stdio,
            service,
            Some(child),
            changes,
            stderr,
            ended,
            timeout,
        )),
        Ok(Err(err)) => {
            let status = child.exit_status_within(EXIT_STATUS_WAIT).await;
            child.kill_now();
            Err(stdio_init_error(&err, status))
        }
        Err(_) => {
            child.kill_now();
            Err(McpError::Timeout)
        }
    }
}

fn stdio_init_error(
    err: &ClientInitializeError,
    status: Option<std::process::ExitStatus>,
) -> McpError {
    if let Some(status) = status {
        return McpError::Spawn(format!(
            "the server {} before it finished starting",
            stdio::describe_exit(status)
        ));
    }
    match err {
        ClientInitializeError::ConnectionClosed(_)
        | ClientInitializeError::TransportError { .. } => {
            McpError::Spawn("the server closed its output before it finished starting".into())
        }
        other => init_error(other, false),
    }
}

fn init_error(err: &ClientInitializeError, token: bool) -> McpError {
    match err {
        ClientInitializeError::JsonRpcError(data) => McpError::Server(server_message(data)),
        ClientInitializeError::Cancelled => McpError::Cancelled,
        ClientInitializeError::ConnectionClosed(_) => {
            McpError::Connect("the connection closed before the server answered".into())
        }
        ClientInitializeError::TransportError { error, .. } => {
            McpError::Connect(describe(error.error.as_ref(), token))
        }
        ClientInitializeError::NoCompatibleProtocolVersion { .. } => {
            McpError::Protocol("the server supports no protocol version Hatoba speaks".into())
        }
        _ => McpError::Protocol("the server did not answer initialize correctly".into()),
    }
}

async fn connect_http(
    url: &str,
    headers: &[(String, Zeroizing<String>)],
    http: &reqwest::Client,
    timeout: Duration,
) -> Result<McpConnection, McpError> {
    let url = server_url(url)?;
    let token = headers
        .iter()
        .any(|(name, _)| name.trim().eq_ignore_ascii_case("authorization"));
    let headers = header_map(headers)?;
    let config =
        StreamableHttpClientTransportConfig::with_uri(url.as_str()).custom_headers(headers);
    let transport = StreamableHttpClientTransport::with_client(http.clone(), config);
    let changes = Arc::new(ListChanges::default());
    let ended = Ended {
        session: CancellationToken::new(),
        stderr: None,
    };
    let transport = Watched {
        inner: transport,
        changes: changes.clone(),
        _ended: ended.session.clone().drop_guard(),
    };
    match tokio::time::timeout(timeout, rmcp::serve_client(Handler, transport)).await {
        Ok(Ok(service)) => Ok(McpConnection::new(
            Kind::Http { token },
            service,
            None,
            changes,
            StderrTail::new(),
            ended,
            timeout,
        )),
        Ok(Err(err)) => Err(init_error(&err, token)),
        Err(_) => Err(McpError::Timeout),
    }
}

fn server_url(url: &str) -> Result<url::Url, McpError> {
    crate::provider::validate_base_url(url).map_err(|e| match e {
        AiError::InvalidUrl(message) => {
            McpError::InvalidUrl(message.replace("base URL", "server URL"))
        }
        other => McpError::InvalidUrl(other.to_string()),
    })
}

/// Messages name the header, never its value.
fn header_map(
    headers: &[(String, Zeroizing<String>)],
) -> Result<HashMap<HeaderName, HeaderValue>, McpError> {
    let mut map = HashMap::new();
    for (name, value) in headers {
        let name = name.trim();
        let header = HeaderName::from_bytes(name.as_bytes()).map_err(|_| {
            McpError::InvalidConfig(format!(
                "\"{}\" is not a valid header name",
                clean_message(name)
            ))
        })?;
        if RESERVED_HEADERS.contains(&header.as_str()) {
            return Err(McpError::InvalidConfig(format!(
                "the {name} header is set by the MCP transport and cannot be configured"
            )));
        }
        let mut value = HeaderValue::from_str(value.trim()).map_err(|_| {
            McpError::InvalidConfig(format!(
                "the value of the {name} header contains characters an HTTP header cannot carry"
            ))
        })?;
        value.set_sensitive(true);
        map.insert(header, value);
    }
    Ok(map)
}

/// A transport failure as one line without the URL (reqwest puts it in its messages).
fn describe(err: &(dyn std::error::Error + Send + Sync + 'static), token: bool) -> String {
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(e) = current {
        if let Some(e) = e.downcast_ref::<StreamableHttpError<reqwest::Error>>() {
            return http_error_message(e, token);
        }
        if let Some(e) = e.downcast_ref::<reqwest::Error>() {
            return network_message(e);
        }
        current = e.source();
    }
    clean_message(&strip_urls(&err.to_string()))
}

fn network_message(err: &reqwest::Error) -> String {
    match network_error(err) {
        AiError::Network(message) => message,
        other => other.to_string(),
    }
}

/// `token`: the configuration sends an `Authorization` header, so a 401, with a challenge or
/// without one, means the server refused that token.
fn http_error_message(err: &StreamableHttpError<reqwest::Error>, token: bool) -> String {
    const TOKEN_REFUSED: &str = "the token is invalid or has expired (HTTP 401)";
    match err {
        StreamableHttpError::Client(e) => network_message(e),
        StreamableHttpError::AuthRequired(_) if token => TOKEN_REFUSED.into(),
        StreamableHttpError::UnexpectedServerResponse(message)
            if token && message.starts_with("HTTP 401") =>
        {
            TOKEN_REFUSED.into()
        }
        StreamableHttpError::AuthRequired(_) => "the server requires authorization (HTTP 401): \
             give it the credentials it expects as a request header; Hatoba does not sign in \
             to MCP servers with OAuth"
            .into(),
        StreamableHttpError::InsufficientScope(_) => {
            "the server refused the credentials (HTTP 403)".into()
        }
        StreamableHttpError::UnexpectedServerResponse(message) => {
            clean_message(&strip_urls(message))
        }
        StreamableHttpError::UnexpectedContentType(_) => {
            "the server answered with neither JSON nor an event stream; is this an MCP endpoint?"
                .into()
        }
        StreamableHttpError::SessionExpired => "the server ended the session".into(),
        other => clean_message(&strip_urls(&other.to_string())),
    }
}

/// Removes `(…)` groups that follow "url" (reqwest's "for url (…)"), and any `http(s)://…` word.
fn strip_urls(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(start) = rest.find("url (") {
        out.push_str(&rest[..start]);
        out.push_str("url");
        rest = &rest[start + 5..];
        match rest.find(')') {
            Some(end) => rest = &rest[end + 1..],
            None => rest = "",
        }
    }
    out.push_str(rest);
    out.split(' ')
        .map(|word| {
            if word.contains("http://") || word.contains("https://") {
                "<url>"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn server_message(data: &ErrorData) -> String {
    let message = clean_message(&data.message);
    if message.is_empty() {
        format!("code {}", data.code.0)
    } else {
        format!("{message} (code {})", data.code.0)
    }
}

fn convert_tool(tool: Tool) -> McpTool {
    let annotations = tool.annotations.unwrap_or_default();
    McpTool {
        name: tool.name.into_owned(),
        description: tool.description.map(|d| d.into_owned()).unwrap_or_default(),
        input_schema: Value::Object((*tool.input_schema).clone()),
        annotations: ToolAnnotations {
            title: tool.title.or(annotations.title),
            read_only_hint: annotations.read_only_hint,
            destructive_hint: annotations.destructive_hint,
            idempotent_hint: annotations.idempotent_hint,
            open_world_hint: annotations.open_world_hint,
        },
    }
}

fn tool_from_value(tool: &Value) -> Option<McpTool> {
    let name = tool.get("name")?.as_str()?.to_owned();
    let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_owned);
    let annotations = tool.get("annotations");
    let hint = |key: &str| {
        annotations
            .and_then(|a| a.get(key))
            .and_then(Value::as_bool)
    };
    Some(McpTool {
        name,
        description: text(tool.get("description")).unwrap_or_default(),
        input_schema: tool
            .get("inputSchema")
            .filter(|schema| schema.is_object())
            .cloned()
            .unwrap_or_else(|| serde_json::json!({"type": "object"})),
        annotations: ToolAnnotations {
            title: text(tool.get("title")).or_else(|| text(annotations?.get("title"))),
            read_only_hint: hint("readOnlyHint"),
            destructive_hint: hint("destructiveHint"),
            idempotent_hint: hint("idempotentHint"),
            open_world_hint: hint("openWorldHint"),
        },
    })
}

fn result_value(result: ServerResult) -> Value {
    match result {
        ServerResult::CustomResult(CustomResult(value)) => value,
        other => serde_json::to_value(&other).unwrap_or(Value::Null),
    }
}

fn text_field(item: &Value, key: &str) -> Option<String> {
    item.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn prompt_from_value(prompt: &Value) -> Option<McpPrompt> {
    let arguments = prompt
        .get("arguments")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|a| {
                    Some(McpPromptArgument {
                        name: text_field(a, "name")?,
                        description: text_field(a, "description").unwrap_or_default(),
                        required: a.get("required").and_then(Value::as_bool).unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(McpPrompt {
        name: text_field(prompt, "name")?,
        title: text_field(prompt, "title"),
        description: text_field(prompt, "description").unwrap_or_default(),
        arguments,
    })
}

fn resource_from_value(resource: &Value) -> Option<McpResource> {
    let uri = text_field(resource, "uri")?;
    Some(McpResource {
        name: text_field(resource, "name").unwrap_or_else(|| uri.clone()),
        title: text_field(resource, "title"),
        description: text_field(resource, "description").unwrap_or_default(),
        mime_type: text_field(resource, "mimeType"),
        uri,
    })
}

#[must_use]
pub fn prompt_text(result: &Value) -> Option<String> {
    let messages = result.get("messages").and_then(Value::as_array)?;
    if messages.is_empty() {
        return None;
    }
    let role = |m: &Value| {
        m.get("role")
            .and_then(Value::as_str)
            .unwrap_or("user")
            .to_owned()
    };
    let roles = messages.iter().any(|m| role(m) != "user");
    let parts: Vec<String> = messages
        .iter()
        .map(|m| {
            let content = m.get("content").map(block_text).unwrap_or_default();
            if roles {
                let name: String = role(m)
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .take(20)
                    .collect();
                format!("[{name}]\n{content}")
            } else {
                content.into_owned()
            }
        })
        .collect();
    Some(parts.join("\n\n"))
}

/// A resource with no text content at all is an error, since there is nothing to attach.
pub fn resource_text(result: &Value) -> Result<String, McpError> {
    let contents = result
        .get("contents")
        .and_then(Value::as_array)
        .filter(|contents| !contents.is_empty())
        .ok_or_else(|| McpError::Protocol("the answer to resources/read has no contents".into()))?;
    let mut text = false;
    let parts: Vec<&str> = contents
        .iter()
        .map(|c| match c.get("text").and_then(Value::as_str) {
            Some(t) => {
                text = true;
                t
            }
            None => "[binary content omitted]",
        })
        .collect();
    if !text {
        return Err(McpError::Protocol(
            "the resource has no text content, only binary content, which Hatoba does not attach"
                .into(),
        ));
    }
    Ok(parts.join("\n"))
}

fn typed_tool_result(result: &CallToolResult) -> McpToolResult {
    typed_tool_result_capped(result, MAX_MCP_RESULT_CHARS)
}

fn typed_tool_result_capped(result: &CallToolResult, max_chars: usize) -> McpToolResult {
    let mut out = BoundedText::new(max_chars);
    if !result.content.is_empty() {
        for (i, block) in result.content.iter().enumerate() {
            if i > 0 {
                out.push_str("\n");
            }
            out.push_str(typed_block_text(block));
        }
    } else if let Some(structured) = result.structured_content.as_ref().filter(|v| !v.is_null()) {
        out.push_json(structured);
    }
    McpToolResult {
        is_error: result.is_error.unwrap_or(false),
        content: out.finish(),
    }
}

fn typed_block_text(block: &ContentBlock) -> &str {
    match block {
        ContentBlock::Text(text) => text.text.as_str(),
        ContentBlock::Image(_) => "[image content omitted]",
        ContentBlock::Audio(_) => "[audio content omitted]",
        ContentBlock::ResourceLink(_) => "[resource_link content omitted]",
        ContentBlock::Resource(embedded) => match &embedded.resource {
            ResourceContents::TextResourceContents { text, .. } => text.as_str(),
            ResourceContents::BlobResourceContents { .. } | _ => "[resource content omitted]",
        },
        _ => "[content omitted]",
    }
}

/// Reduces a `CallToolResult` (as JSON, so content types unknown to the SDK work too) to text,
/// capped to [`MAX_MCP_RESULT_CHARS`].
pub(super) fn tool_result(result: &Value) -> McpToolResult {
    tool_result_capped(result, MAX_MCP_RESULT_CHARS)
}

fn tool_result_capped(result: &Value, max_chars: usize) -> McpToolResult {
    let is_error = result
        .get("isError")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut out = BoundedText::new(max_chars);
    let blocks = result
        .get("content")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    if !blocks.is_empty() {
        for (i, block) in blocks.iter().enumerate() {
            if i > 0 {
                out.push_str("\n");
            }
            out.push_str(&block_text(block));
        }
    } else if let Some(structured) = result.get("structuredContent").filter(|v| !v.is_null()) {
        out.push_json(structured);
    }
    McpToolResult {
        is_error,
        content: out.finish(),
    }
}

fn block_text(block: &Value) -> Cow<'_, str> {
    let kind = block.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "text" => Cow::Borrowed(
            block
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        ),
        "resource" => match block.pointer("/resource/text").and_then(Value::as_str) {
            Some(text) => Cow::Borrowed(text),
            None => Cow::Borrowed("[resource content omitted]"),
        },
        "" => Cow::Borrowed("[content omitted]"),
        other => {
            let name: String = other
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/' | '.'))
                .take(40)
                .collect();
            Cow::Owned(format!("[{name} content omitted]"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::truncate_result_to;
    use serde_json::json;

    #[test]
    fn results_keep_text_and_name_other_content() {
        let result = tool_result(&json!({
            "content": [
                {"type": "text", "text": "first"},
                {"type": "image", "data": "aGk=", "mimeType": "image/png"},
                {"type": "audio", "data": "aGk=", "mimeType": "audio/wav"},
                {"type": "resource_link", "uri": "file:///x", "name": "x"},
                {"type": "resource", "resource": {"uri": "file:///a", "text": "embedded"}},
                {"type": "resource", "resource": {"uri": "file:///b", "blob": "aGk="}},
                {"type": "hologram\n<script>"},
                {"text": "no type"},
                {"type": "text", "text": "last"}
            ],
            "isError": true
        }));
        assert!(result.is_error);
        assert_eq!(
            result.content,
            "first\n[image content omitted]\n[audio content omitted]\n\
             [resource_link content omitted]\nembedded\n[resource content omitted]\n\
             [hologramscript content omitted]\n[content omitted]\nlast"
        );

        let structured = tool_result(&json!({"content": [], "structuredContent": {"a": 1}}));
        assert_eq!(structured.content, r#"{"a":1}"#);
        assert!(!structured.is_error);
        assert_eq!(tool_result(&json!({})).content, "");
    }

    #[test]
    fn typed_results_match_json_and_preserve_head_tail_truncation() {
        let payload = json!({
            "content": [
                {"type": "text", "text": "first"},
                {"type": "image", "data": "A".repeat(100_000), "mimeType": "image/png"},
                {"type": "audio", "data": "B".repeat(100_000), "mimeType": "audio/wav"},
                {"type": "resource_link", "uri": "file:///x", "name": "x"},
                {"type": "resource", "resource": {"uri": "file:///a", "text": "embedded"}},
                {"type": "resource", "resource": {"uri": "file:///b", "blob": "C".repeat(100_000)}},
                {"type": "text", "text": "last"}
            ],
            "isError": true
        });
        let typed: CallToolResult = serde_json::from_value(payload.clone()).unwrap();
        assert_eq!(typed_tool_result(&typed), tool_result(&payload));

        let head = "H".repeat(20_000);
        let mid = "M".repeat(30_000);
        let tail = "T".repeat(40_000);
        let huge = json!({
            "content": [
                {"type": "text", "text": head},
                {"type": "text", "text": mid},
                {"type": "text", "text": tail},
            ]
        });
        let expected = truncate_result_to(&format!("{head}\n{mid}\n{tail}"), MAX_MCP_RESULT_CHARS);
        let typed_huge: CallToolResult = serde_json::from_value(huge.clone()).unwrap();
        assert_eq!(typed_tool_result(&typed_huge).content, expected);
        assert_eq!(tool_result(&huge).content, expected);

        let structured_val = json!({"content": [], "structuredContent": {"k": "v".repeat(200)}});
        let typed_structured: CallToolResult =
            serde_json::from_value(structured_val.clone()).unwrap();
        let expected = truncate_result_to(&structured_val["structuredContent"].to_string(), 60);
        assert_eq!(
            typed_tool_result_capped(&typed_structured, 60).content,
            expected
        );
        assert_eq!(tool_result_capped(&structured_val, 60).content, expected);
    }

    #[test]
    fn urls_are_stripped_from_messages() {
        assert_eq!(
            strip_urls("error sending request for url (https://h.example/mcp?key=s3cret): refused"),
            "error sending request for url: refused"
        );
        assert_eq!(
            strip_urls("HTTP 500: see https://h.example/x?token=abc for details"),
            "HTTP 500: see <url> for details"
        );
    }

    #[test]
    fn headers_are_sensitive_and_checked() {
        let headers = vec![
            (
                "Authorization".to_owned(),
                Zeroizing::new("Bearer s3cret".to_owned()),
            ),
            ("X-Team".to_owned(), Zeroizing::new(" t1 ".to_owned())),
        ];
        let map = header_map(&headers).unwrap();
        assert!(map.values().all(HeaderValue::is_sensitive));
        assert_eq!(map[&HeaderName::from_static("x-team")], "t1");
        assert!(!format!("{map:?}").contains("s3cret"));

        for (name, value) in [("Mcp-Session-Id", "x"), ("Accept", "x"), ("bad name", "x")] {
            let headers = vec![(name.to_owned(), Zeroizing::new(value.to_owned()))];
            assert!(matches!(
                header_map(&headers),
                Err(McpError::InvalidConfig(_))
            ));
        }
        let headers = vec![("X-Key".to_owned(), Zeroizing::new("se\ncret".to_owned()))];
        let err = header_map(&headers).unwrap_err().to_string();
        assert!(err.contains("X-Key") && !err.contains("cret"), "{err}");
    }

    #[test]
    fn tools_convert_with_annotations() {
        let tool: Tool = serde_json::from_value(json!({
            "name": "read_file",
            "title": "Read file",
            "description": "Reads a file",
            "inputSchema": {"type": "object", "properties": {"path": {"type": "string"}}},
            "annotations": {"title": "ignored", "readOnlyHint": true, "openWorldHint": false}
        }))
        .unwrap();
        let tool = convert_tool(tool);
        assert_eq!(tool.name, "read_file");
        assert_eq!(tool.description, "Reads a file");
        assert_eq!(tool.input_schema["properties"]["path"]["type"], "string");
        assert_eq!(
            tool.annotations,
            ToolAnnotations {
                title: Some("Read file".into()),
                read_only_hint: Some(true),
                destructive_hint: None,
                idempotent_hint: None,
                open_world_hint: Some(false),
            }
        );
        let bare: Tool = serde_json::from_value(json!({
            "name": "t", "inputSchema": {"type": "object"},
            "annotations": {"title": "From annotations"}
        }))
        .unwrap();
        let bare = convert_tool(bare);
        assert_eq!(bare.description, "");
        assert_eq!(bare.annotations.title.as_deref(), Some("From annotations"));
    }
}
