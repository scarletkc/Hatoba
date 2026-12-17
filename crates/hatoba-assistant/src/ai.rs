//! A turn waits until every tool call of a response has a stored result before it sends the
//! next request. The frontend may run several calls of a response at once, and their
//! results are stored in the order of the calls. What is stored is exactly what the model
//! receives (§13.7).
//!
//! From the first message whose MCP tool definitions come to a tenth of the window, the
//! conversation's requests offer `search_tools` and `call_mcp_tool` in their place, and its
//! messages list the tools in an `mcp_tools` note, so the tool definitions and the system
//! prompt stay the same whatever the servers do. A Compact request is the request a turn
//! would send next with the instruction after it, built by the same function, so it reuses
//! the prefix the provider cached.
//!
//! Locks: the vault mutex is taken before the manager's own maps, never while holding one.
//! A turn checks its cancellation token under the vault lock before every write, and every
//! stop cancels under the vault lock, so nothing a stopped turn does reaches the vault or
//! its channel after the stop. [`AiEnv::changed`] runs only after the vault guard is
//! dropped, because the sync status it emits reads the vault.
//!
//! Logs carry conversation ids, statuses and error kinds, never messages, tool inputs or
//! results, provider messages or keys.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hatoba_ai::chat::{ChatRequest, ToolDef};
use hatoba_ai::entry::{AiEntry, AssistantEntry, AutoVerdict, Finish, ToolCall, ToolStatus};
use hatoba_ai::mcp::MCP_PREFIX;
use hatoba_ai::provider::{Effort, ModelSpec, ProviderConfig};
use hatoba_core::Vault;
use hatoba_core::sync::SharedVault;
use serde::de::DeserializeOwned;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use crate::dto::{AiTurnContext, AiTurnEndReason, AiTurnEvent};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::http::Http;
use crate::mcp::McpManager;

pub use entries::find_conversation;
pub use history::search;
pub use job::{ResolvedCall, resolve_call, session_server};
pub use request::{drop_levels_of_old_protocol, model_spec, provider_config};
pub use skills::{skill_commands, skill_text};
pub use view::{conversation_view, conversation_view_at, error_kind};

pub const MAX_TITLE_CHARS: usize = 200;

pub trait EventSink: Send + Sync + 'static {
    fn send(&self, event: AiTurnEvent);
}

pub trait AiEnv: Send + Sync + 'static {
    /// Never called with the vault guard held.
    fn changed(&self);
    fn session(&self, session_id: &str) -> Option<conn::Conn>;
    fn server_id(&self, session_id: &str) -> Option<String> {
        match self.session(session_id)? {
            conn::Conn::Ssh(s) if !s.is_closed() => s.server_id().map(str::to_owned),
            _ => None,
        }
    }
    fn app_version(&self) -> String;
}

pub type TurnTask = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;

#[derive(Clone, Default)]
pub struct AiManager(Arc<Inner>);

#[derive(Default)]
struct Inner {
    http: Http,
    mcp: McpManager,
    turns: Mutex<HashMap<String, Arc<Turn>>>,
    /// They settle the turn once the commands have ended, unless another stop or the lock
    /// settles it first.
    stopping: Mutex<HashMap<String, Waiting>>,
    ops: Mutex<HashMap<u64, Op>>,
    next_op: AtomicU64,
    /// The call writes only over that content. File content, so kept only while the call waits:
    /// until it has a result, or its conversation stops, sends its next request, compacts or is
    /// deleted, or the vault locks.
    file_bases: Mutex<HashMap<(String, String), files::Base>>,
    /// Kept from `ai_judge` until the call's result is stored, which carries the verdict when
    /// Auto decided the call. Only while the call waits: dropped with its result, or when its
    /// conversation stops, sends its next request, compacts or is deleted, or the vault locks.
    pending_verdicts: Mutex<HashMap<(String, String), AutoVerdict>>,
    judge_slots: JudgeSlots,
    /// What the diff of a revert showed the file holding, by conversation, response and call:
    /// Restore anyway writes only over that.
    restore_bases: Mutex<HashMap<(String, String, String), files::Found>>,
    /// No turn starts in them meanwhile, so the model never acts while the file changes under
    /// it, and the next message notes the revert.
    reverts: Mutex<HashSet<String>>,
    seen: files::Seen,
    /// The `edit_file` and `write_file` calls running now, by session: a lock that disconnects
    /// SSH sessions closes a session once they have ended.
    writes: files::Writes,
    /// What `web_search` returned when a provider of no known search turned its native search
    /// away, by base URL and model: later calls get it without asking the provider again, until
    /// the app quits. The tool stays offered, so a conversation's tools never change.
    native_misses: Mutex<HashMap<(String, String), String>>,
    /// Per-conversation incrementally synced entry caches shared across turn requests, `judge`,
    /// `wait_for_results`, and `in_call_order`. Cleared on conversation delete and vault lock.
    entries_cache: Mutex<EntriesCache>,
    /// Conversations whose provider rejected replayed Anthropic `raw` blocks through the stored
    /// entry id; entries after that id still replay newly signed `raw` blocks. Cleared on
    /// compaction, edit-resend, conversation delete, and vault lock.
    no_raw_through: Mutex<HashMap<String, String>>,
    chatgpt_sign_in: Mutex<Option<CancellationToken>>,
}

const ENTRIES_CACHE_CAPACITY: usize = 16;

type EntriesSlot = Arc<Mutex<Option<entries::CachedEntries>>>;

#[derive(Default)]
struct EntriesCache {
    next_touch: u64,
    slots: HashMap<String, (u64, EntriesSlot)>,
}

impl EntriesCache {
    fn get_or_insert(&mut self, conversation_id: &str) -> EntriesSlot {
        self.next_touch = self.next_touch.wrapping_add(1);
        let touch = self.next_touch;
        if let Some((seen, slot)) = self.slots.get_mut(conversation_id) {
            *seen = touch;
            return Arc::clone(slot);
        }
        if self.slots.len() >= ENTRIES_CACHE_CAPACITY
            && let Some(evict) = self
                .slots
                .iter()
                // Prefer evicting slots with no active `Turn` holding a clone.
                .min_by_key(|(_, (seen, slot))| (Arc::strong_count(slot) > 1, *seen))
                .map(|(id, _)| id.clone())
        {
            self.slots.remove(&evict);
        }
        let slot = Arc::new(Mutex::new(None));
        self.slots
            .insert(conversation_id.to_owned(), (touch, Arc::clone(&slot)));
        slot
    }

    fn get(&mut self, conversation_id: &str) -> Option<EntriesSlot> {
        self.next_touch = self.next_touch.wrapping_add(1);
        let touch = self.next_touch;
        let (seen, slot) = self.slots.get_mut(conversation_id)?;
        *seen = touch;
        Some(Arc::clone(slot))
    }

    fn remove(&mut self, conversation_id: &str) -> Option<EntriesSlot> {
        self.slots.remove(conversation_id).map(|(_, slot)| slot)
    }

    fn drain(&mut self) -> Vec<EntriesSlot> {
        self.slots.drain().map(|(_, (_, slot))| slot).collect()
    }
}

/// Across conversations, so calls that several conversations make together do not send the
/// judge's provider a burst it refuses.
const JUDGE_REQUESTS: usize = 4;

struct JudgeSlots(tokio::sync::Semaphore);

impl Default for JudgeSlots {
    fn default() -> Self {
        Self(tokio::sync::Semaphore::new(JUDGE_REQUESTS))
    }
}

struct Op {
    /// `None` for work outside a conversation, which only the lock stops.
    conversation_id: Option<String>,
    /// The tool call an `ai_tool_run` runs, which nothing else runs or answers meanwhile.
    tool_call_id: Option<String>,
    kind: OpKind,
    cancel: CancellationToken,
    ended: CancellationToken,
    /// A stop stores it rather than a cancelled result, and does not count the call as a
    /// running command.
    ran: Option<Ran>,
}

struct Ran {
    status: ToolStatus,
    content: String,
    shown: Option<(String, files::Shown)>,
}

#[derive(Clone, PartialEq, Eq)]
enum OpKind {
    Other,
    Command,
    /// Refuses a side question meanwhile.
    Compact,
    /// Its op belongs to no conversation, so a stop of the turn leaves it alone, and the
    /// conversation does not count as busy while it runs.
    Side {
        conversation_id: String,
        question_id: u32,
    },
}

impl Op {
    fn side_of(&self, conversation_id: &str) -> Option<u32> {
        match &self.kind {
            OpKind::Side {
                conversation_id: of,
                question_id,
            } if of == conversation_id => Some(*question_id),
            _ => None,
        }
    }
}

pub struct OpGuard<'a> {
    inner: &'a Inner,
    id: u64,
    cancel: CancellationToken,
    ended: CancellationToken,
}

impl OpGuard<'_> {
    pub fn token(&self) -> &CancellationToken {
        &self.cancel
    }
}

impl Drop for OpGuard<'_> {
    fn drop(&mut self) {
        guard(&self.inner.ops).remove(&self.id);
        self.ended.cancel();
    }
}

struct Turn {
    cancel: CancellationToken,
    sink: Arc<dyn EventSink>,
    context: AiTurnContext,
    /// The identification string of the tab's SSH server when the turn started, so every
    /// request of the turn has the same system prompt.
    server_id: Option<String>,
    results: Notify,
    /// Wakes the results of the turn that wait for an earlier call's ([`AiManager::in_call_order`])
    /// when a result of the conversation is stored, and when the turn ends or stops.
    waiting: Notify,
    /// `turn_ended` was sent; nothing else is sent after it.
    ended: AtomicBool,
    /// A stop takes it under the vault guard and stores what the user saw.
    streamed: Mutex<Option<Streamed>>,
    /// Entry id of the newest assistant response stored in this turn, so tool and judge checks
    /// can read only from that response onward.
    response: Mutex<Option<String>>,
    /// Shared incrementally synced entry cache for this conversation (`None` in standalone
    /// `wait_for_results` unit tests).
    entries: Option<EntriesSlot>,
}

struct Waiting {
    /// Tells the stop from a later one of the same conversation, which may start once another
    /// stop or a message settled this one.
    id: u64,
    halted: Halted,
    waited: Vec<String>,
}

struct Halted {
    turn: Option<Arc<Turn>>,
    streamed: Option<(Streamed, bool)>,
}

struct Streamed {
    provider_id: String,
    model_id: String,
    text: String,
    /// Calls whose arguments are complete; a call still streaming has sent nothing yet.
    tool_calls: Vec<ToolCall>,
    shell: Option<String>,
    mcp_servers: Option<Vec<String>>,
}

impl Streamed {
    /// Stored without the reasoning (a signed thinking block cannot be replayed half done) or a
    /// `raw`, so later requests rebuild it from its fields.
    fn into_entry(self, terminal: bool) -> Option<AssistantEntry> {
        if self.text.trim().is_empty() && self.tool_calls.is_empty() {
            return None;
        }
        Some(AssistantEntry {
            provider_id: self.provider_id,
            model_id: self.model_id,
            text: self.text,
            finish: if self.tool_calls.is_empty() {
                Finish::Stop
            } else {
                Finish::ToolCalls
            },
            tool_calls: self.tool_calls,
            terminal: Some(terminal),
            shell: self.shell,
            mcp_servers: self.mcp_servers,
            interrupted: true,
            ..AssistantEntry::default()
        })
    }
}

impl Turn {
    fn emit(&self, event: AiTurnEvent) {
        if !self.ended.load(Ordering::Acquire) {
            self.sink.send(event);
        }
    }

    fn end(&self, reason: AiTurnEndReason) {
        if !self.ended.swap(true, Ordering::AcqRel) {
            self.sink.send(AiTurnEvent::TurnEnded { reason });
        }
    }

    /// A cancelled turn is ended by what cancelled it (a stop or a deletion), after the entries
    /// a stop stores, so its task never sends `turn_ended` before them.
    fn finish(&self, reason: AiTurnEndReason) {
        if !self.cancel.is_cancelled() {
            self.end(reason);
        }
    }
}

enum Halt {
    Stopped,
    Failed(String),
    Idle,
}

impl From<AppError> for Halt {
    fn from(e: AppError) -> Self {
        if e.code == ErrorCode::Locked {
            Self::Stopped
        } else {
            Self::Failed(e.detail)
        }
    }
}

struct Request {
    provider_id: String,
    provider: ProviderConfig,
    model: ModelSpec,
    effort: Option<Effort>,
    system: String,
    tools: Vec<ToolDef>,
    entries: Vec<Arc<AiEntry>>,
    raw_from: usize,
    last_entry_id: Option<String>,
}

impl Request {
    fn chat(&self) -> ChatRequest<'_, Arc<AiEntry>> {
        ChatRequest {
            provider_id: &self.provider_id,
            model: &self.model,
            system: &self.system,
            tools: &self.tools,
            entries: &self.entries,
            effort: self.effort,
            raw_from: self.raw_from,
        }
    }
}

fn guard<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn lock(vault: &SharedVault) -> MutexGuard<'_, Vault> {
    guard(vault)
}

fn unlocked(vault: &SharedVault) -> AppResult<MutexGuard<'_, Vault>> {
    let v = lock(vault);
    if v.is_unlocked() {
        Ok(v)
    } else {
        Err(AppError::locked())
    }
}

impl AiManager {
    pub fn with_mcp(mcp: McpManager) -> Self {
        Self(Arc::new(Inner {
            mcp,
            ..Inner::default()
        }))
    }

    /// Returns the token that cancels the sign-in, which `parent` (the sign-in's op, which the
    /// lock cancels) cancels too. A sign-in still waiting is cancelled.
    pub fn chatgpt_sign_in_started(&self, parent: &CancellationToken) -> CancellationToken {
        let cancel = parent.child_token();
        if let Some(previous) = guard(&self.0.chatgpt_sign_in).replace(cancel.clone()) {
            previous.cancel();
        }
        cancel
    }

    pub fn chatgpt_sign_in_cancel(&self) {
        if let Some(cancel) = guard(&self.0.chatgpt_sign_in).take() {
            cancel.cancel();
        }
    }

    pub fn http(&self) -> reqwest::Client {
        self.0.http.client()
    }

    /// Requests already sent keep theirs, and so do MCP servers already connected.
    pub fn set_proxy(&self, proxy: Option<reqwest::Proxy>) {
        self.0.http.set_proxy(proxy.clone());
        self.0.mcp.set_proxy(proxy.clone());
        hatoba_ai::web::clear_fetch_cache();
        chatgpt::sessions().set_http(hatoba_ai::provider::http_client_through(proxy));
    }
}

fn parse<T: DeserializeOwned>(arguments: &str) -> Result<T, String> {
    let arguments = if arguments.trim().is_empty() {
        "{}"
    } else {
        arguments
    };
    serde_json::from_str(arguments).map_err(|e| format!("The arguments are not valid: {e}."))
}

mod blocks;
mod calls;
mod changes;
pub mod chatgpt;
mod compact;
pub mod conn;
mod conversations;
mod entries;
mod files;
mod history;
mod job;
mod judge;
pub mod memory;
pub mod mentions;
pub mod models_dev;
mod notes;
mod ops;
mod places;
mod request;
mod search;
mod side;
mod skills;
#[cfg(test)]
mod tests;
mod turn;
mod view;
