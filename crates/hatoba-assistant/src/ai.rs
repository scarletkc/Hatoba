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
    /// Conversations whose provider rejected replayed Anthropic `raw` blocks through the stored
    /// entry id; entries after that id still replay newly signed `raw` blocks. Cleared on
    /// compaction, conversation delete, and vault lock; an edit lowers it to the newest entry
    /// it keeps.
    no_raw_through: Mutex<HashMap<String, String>>,
    /// The provider and the version of its record that each conversation's last turn request
    /// went out with: a suggestion goes only there. Cleared on conversation delete and vault
    /// lock.
    answered_by: Mutex<HashMap<String, (String, i64)>>,
    chatgpt_sign_in: Mutex<Option<CancellationToken>>,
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
    /// Like a side question's, its op belongs to no conversation.
    Suggestion {
        conversation_id: String,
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

    fn suggests_for(&self, conversation_id: &str) -> bool {
        matches!(&self.kind, OpKind::Suggestion { conversation_id: of } if of == conversation_id)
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
    /// The reply that broke off and that the turn asks for again. The turn's requests leave it
    /// out, and it stays stored until something takes its place ([`Self::replace_cut_off`]), so a
    /// retry that gets nothing loses nothing. A summary written before the retry's answer keeps it
    /// for good.
    cut_off: Mutex<Option<CutOff>>,
    /// Entry id of the newest response the turn stored, where an open call's checks read from
    /// when the turn's entries are behind ([`AiManager::open_entries`]).
    response: Mutex<Option<String>>,
    /// The conversation's entries while the turn runs, shared by its requests and by the calls,
    /// verdicts and side questions made meanwhile. Dropped when the turn ends or stops, so they
    /// stay in memory no longer than the turn. No `AiManager` map lock is held while it is
    /// locked, so code holding it may take them.
    entries: Mutex<TurnEntries>,
    /// Set when a retry starts and its context shows other MCP tools or skills than there are now.
    relisted: Mutex<Option<Relisted>>,
}

/// The lists of MCP tools and skills that a retried turn's requests have, as an entry of their own
/// that is never stored, right after the entry the retry went on from. A retry stores no message,
/// and the conversation's next one has them if they still hold.
struct Relisted {
    after: String,
    lists: Arc<AiEntry>,
}

struct CutOff {
    entry_id: String,
    /// The panel still shows it.
    shown: bool,
}

#[derive(Default)]
struct TurnEntries {
    cached: Option<entries::CachedEntries>,
    /// Set when the turn ends or stops: what reads them after reads them for itself only.
    dropped: bool,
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
}

impl Streamed {
    fn is_blank(&self) -> bool {
        self.text.trim().is_empty() && self.tool_calls.is_empty()
    }

    /// Stored without the reasoning (a signed thinking block cannot be replayed half done) or a
    /// `raw`, so later requests rebuild it from its fields. Also when nothing had arrived, since
    /// only this entry keeps that the user stopped the turn.
    fn into_entry(self, terminal: bool) -> AssistantEntry {
        AssistantEntry {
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
            interrupted: true,
            ..AssistantEntry::default()
        }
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

    fn leave_out_cut_off(&self, entries: &mut entries::Entries) {
        if let Some(CutOff { entry_id, .. }) = guard(&self.cut_off).as_ref()
            && entries.cut_off_reply().as_ref() == Some(entry_id)
        {
            entries.truncate_from(entry_id);
        }
    }

    /// The panel shows the new reply instead, once some of it is there to be kept.
    fn hide_cut_off(&self) {
        if let Some(CutOff { entry_id, shown }) = guard(&self.cut_off).as_mut()
            && std::mem::take(shown)
        {
            self.emit(AiTurnEvent::Removed {
                entry_id: entry_id.clone(),
            });
        }
    }

    fn has_cut_off(&self) -> bool {
        guard(&self.cut_off).is_some()
    }

    fn shows_cut_off(&self) -> bool {
        guard(&self.cut_off).as_ref().is_some_and(|c| c.shown)
    }

    /// Deletes the reply that broke off, just before the turn stores what takes its place, and
    /// returns its id. When another device went on with the conversation meanwhile, it stays, and
    /// a panel that no longer shows it gets it back with what followed.
    fn replace_cut_off(&self, v: &mut Vault, conversation_id: &str) -> AppResult<Option<String>> {
        let kept = guard(&self.cut_off)
            .as_ref()
            .map(|c| (c.entry_id.clone(), c.shown));
        let Some((entry_id, shown)) = kept else {
            return Ok(None);
        };
        let stored = entries::Entries::load_from(v, conversation_id, &entry_id)?;
        let last = stored.cut_off_reply().as_ref() == Some(&entry_id);
        if last {
            v.ai_delete_entries_from(conversation_id, &entry_id)?;
            self.hide_cut_off();
        } else if !shown {
            for entry in stored.views() {
                self.emit(AiTurnEvent::Entry { entry });
            }
        }
        *guard(&self.cut_off) = None;
        Ok(last.then_some(entry_id))
    }

    /// Runs `f` on the conversation's entries, synced under the vault guard `v`.
    fn with_entries<T>(
        &self,
        v: &Vault,
        conversation_id: &str,
        f: impl FnOnce(&mut entries::CachedEntries) -> AppResult<T>,
    ) -> AppResult<T> {
        let mut held = guard(&self.entries);
        if held.dropped {
            drop(held);
            return f(&mut entries::CachedEntries::load(v, conversation_id)?);
        }
        let cached = match held.cached.as_mut() {
            Some(cached) => {
                cached.sync(v, conversation_id)?;
                cached
            }
            None => held
                .cached
                .insert(entries::CachedEntries::load(v, conversation_id)?),
        };
        self.leave_out_cut_off(&mut cached.entries);
        f(cached)
    }

    /// Like [`Self::with_entries`] when every change since the entries were read was an append,
    /// which they read past their last entry. After any other change, `f` gets what `read`
    /// reads, and the entries stay behind until the next request syncs them all.
    fn with_appended_entries<T>(
        &self,
        v: &Vault,
        conversation_id: &str,
        read: impl FnOnce() -> AppResult<entries::Entries>,
        f: impl FnOnce(&entries::Entries) -> AppResult<T>,
    ) -> AppResult<T> {
        let mut held = guard(&self.entries);
        if !held.dropped
            && let Some(cached) = held.cached.as_mut()
            && cached.stamp.rewrite_version == v.ai_entries_stamp().rewrite_version
        {
            cached.sync(v, conversation_id)?;
            self.leave_out_cut_off(&mut cached.entries);
            return f(&cached.entries);
        }
        drop(held);
        f(&read()?)
    }

    /// Replaces the entries with a copy synced under the caller's vault guard.
    fn seed_entries(&self, cached: entries::CachedEntries) {
        let mut held = guard(&self.entries);
        if !held.dropped {
            held.cached = Some(cached);
        }
    }

    /// Advances the entries in place right after `append`, when no other write came between.
    fn record_appended_entry(
        &self,
        before: hatoba_core::AiEntriesStamp,
        entry_id: String,
        entry: Arc<AiEntry>,
        after: hatoba_core::AiEntriesStamp,
    ) {
        if let Some(cached) = guard(&self.entries).cached.as_mut()
            && cached.stamp == before
            && cached
                .entries
                .ids
                .last()
                .is_none_or(|last| entry_id.as_str() > last.as_str())
        {
            cached.push_shared(entry_id, entry, after);
        }
    }

    fn take_entries(&self) -> Option<entries::CachedEntries> {
        guard(&self.entries).cached.take()
    }

    /// Takes the entries out, synced under the vault guard `v`, for a caller that writes to the
    /// vault while it holds them and gives them back with [`Self::seed_entries`].
    fn synced_entries(
        &self,
        v: &Vault,
        conversation_id: &str,
    ) -> AppResult<entries::CachedEntries> {
        let mut cached = match self.take_entries() {
            Some(mut cached) => {
                cached.sync(v, conversation_id)?;
                cached
            }
            None => entries::CachedEntries::load(v, conversation_id)?,
        };
        self.leave_out_cut_off(&mut cached.entries);
        Ok(cached)
    }

    fn drop_entries(&self) {
        let mut held = guard(&self.entries);
        held.dropped = true;
        held.cached = None;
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
    /// See [`compact::usable_window`].
    usable_window: u64,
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
mod suggest;
#[cfg(test)]
mod tests;
mod turn;
mod view;
