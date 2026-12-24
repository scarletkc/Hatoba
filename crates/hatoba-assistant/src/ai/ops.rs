use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hatoba_ai::entry::{AiEntry, EntryBody, ToolStatus};
use hatoba_ai::tools::{self, BuiltinTool};
use hatoba_core::sync::SharedVault;
use hatoba_core::{AiEntriesStamp, Vault};
use hatoba_ssh::remote_command;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::entries::{CachedEntries, Entries, append, cancel_open_calls, find_conversation};
use super::view::entry_view;
use super::{
    AiEnv, AiManager, EventSink, Halted, Op, OpGuard, OpKind, Ran, Turn, TurnEntries, Waiting,
    files, guard, lock,
};
use crate::dto::{AiEntryView, AiTurnContext, AiTurnEndReason, AiTurnEvent};
use crate::error::{AppError, AppResult};
use crate::now_ms;

impl AiManager {
    pub fn is_running(&self, conversation_id: &str) -> bool {
        guard(&self.0.turns).contains_key(conversation_id)
            || guard(&self.0.stopping).contains_key(conversation_id)
    }

    fn running_conversations(&self) -> Vec<String> {
        let mut ids: Vec<String> = guard(&self.0.turns).keys().cloned().collect();
        ids.extend(guard(&self.0.stopping).keys().cloned());
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// The conversations whose work would be lost if the app ended now: a turn, also one that
    /// waits for an approval, a compaction or a side question. Never waits for the vault's mutex.
    pub fn unfinished(&self) -> Vec<String> {
        let mut ids = self.running_conversations();
        ids.extend(
            guard(&self.0.ops)
                .values()
                // Stopped, but its guard has yet to drop.
                .filter(|op| !op.cancel.is_cancelled())
                .filter_map(|op| match &op.kind {
                    OpKind::Compact => op.conversation_id.clone(),
                    OpKind::Side {
                        conversation_id, ..
                    } => Some(conversation_id.clone()),
                    // Nothing the user asked for is lost with a suggestion.
                    OpKind::Other | OpKind::Command | OpKind::Suggestion { .. } => None,
                }),
        );
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    pub(super) fn running(&self, conversation_id: &str) -> Option<Arc<Turn>> {
        guard(&self.0.turns).get(conversation_id).cloned()
    }

    /// Runs `f` on all the conversation's entries, read under the vault guard `v`: those of its
    /// running turn, synced, or else read for this call only.
    pub(super) fn sync_entries<T>(
        &self,
        v: &Vault,
        conversation_id: &str,
        f: impl FnOnce(&Entries) -> AppResult<T>,
    ) -> AppResult<T> {
        self.turn_entries(
            v,
            conversation_id,
            self.running(conversation_id).as_deref(),
            f,
        )
    }

    /// Like [`Self::sync_entries`], through `turn` when the caller runs in one, so a turn that a
    /// stop replaced never fills its successor's entries.
    pub(super) fn turn_entries<T>(
        &self,
        v: &Vault,
        conversation_id: &str,
        turn: Option<&Turn>,
        f: impl FnOnce(&Entries) -> AppResult<T>,
    ) -> AppResult<T> {
        match turn {
            Some(turn) => turn.with_entries(v, conversation_id, |cached| f(&cached.entries)),
            None => f(&Entries::load(v, conversation_id)?),
        }
    }

    /// Runs `f` on the entries an open call's checks read: at least the conversation's newest
    /// response and what follows it. The running turn's when only appends came since it read
    /// them; else read from `response` on, or from the turn's newest response
    /// ([`Entries::load_open`]), rather than all of them again.
    pub(super) fn open_entries<T>(
        &self,
        v: &Vault,
        conversation_id: &str,
        response: Option<&str>,
        f: impl FnOnce(&Entries) -> AppResult<T>,
    ) -> AppResult<T> {
        let Some(turn) = self.running(conversation_id) else {
            return f(&Entries::load_open(v, conversation_id, response)?);
        };
        let hint = match response {
            Some(response) => Some(response.to_owned()),
            None => guard(&turn.response).clone(),
        };
        turn.with_appended_entries(
            v,
            conversation_id,
            || Entries::load_open(v, conversation_id, hint.as_deref()),
            f,
        )
    }

    /// Advances the running turn's entries in place right after `append`, avoiding a later
    /// decrypt when no other write happened meanwhile.
    pub(super) fn record_appended_entry(
        &self,
        conversation_id: &str,
        before: AiEntriesStamp,
        entry_id: String,
        entry: Arc<AiEntry>,
        after: AiEntriesStamp,
    ) {
        if let Some(turn) = self.running(conversation_id) {
            turn.record_appended_entry(before, entry_id, entry, after);
        }
    }

    pub(super) fn raw_from(&self, conversation_id: &str, ids: &[String]) -> usize {
        match guard(&self.0.no_raw_through).get(conversation_id) {
            Some(through) => ids.partition_point(|id| id.as_str() <= through.as_str()),
            None => 0,
        }
    }

    pub(super) fn note_raw_ignored(&self, conversation_id: &str, through: Option<&str>) {
        let Some(through) = through else {
            return;
        };
        let mut map = guard(&self.0.no_raw_through);
        match map.get_mut(conversation_id) {
            Some(existing) if existing.as_str() >= through => {}
            Some(existing) => through.clone_into(existing),
            None => {
                map.insert(conversation_id.to_owned(), through.to_owned());
            }
        }
    }

    pub(super) fn forget_no_raw(&self, conversation_id: &str) {
        guard(&self.0.no_raw_through).remove(conversation_id);
    }

    /// After entries were deleted, a new entry's id only exceeds the newest one left (`last`),
    /// so the bound moves down to it: a deleted id above it would cover new replies.
    pub(super) fn keep_no_raw_within(&self, conversation_id: &str, last: Option<&str>) {
        let mut map = guard(&self.0.no_raw_through);
        let Some(through) = map.get_mut(conversation_id) else {
            return;
        };
        match last {
            Some(last) if last < through.as_str() => last.clone_into(through),
            Some(_) => {}
            None => {
                map.remove(conversation_id);
            }
        }
    }

    /// Registers a turn. The caller stopped the previous one under the same vault guard.
    /// `entries` are the conversation's, read under that guard, when the caller has them.
    pub(super) fn register(
        &self,
        conversation_id: &str,
        context: AiTurnContext,
        server_id: Option<String>,
        sink: Arc<dyn EventSink>,
        entries: Option<CachedEntries>,
    ) -> Arc<Turn> {
        let turn = Arc::new(Turn {
            cancel: CancellationToken::new(),
            sink,
            context,
            server_id,
            results: Notify::new(),
            waiting: Notify::new(),
            ended: AtomicBool::new(false),
            streamed: Mutex::new(None),
            cut_off: Mutex::new(None),
            response: Mutex::new(None),
            entries: Mutex::new(TurnEntries {
                cached: entries,
                dropped: false,
            }),
            relisted: Mutex::new(None),
        });
        guard(&self.0.turns).insert(conversation_id.to_owned(), Arc::clone(&turn));
        turn
    }

    pub(super) fn forget(&self, conversation_id: &str, turn: &Arc<Turn>) {
        turn.drop_entries();
        let mut turns = guard(&self.0.turns);
        if turns
            .get(conversation_id)
            .is_some_and(|t| Arc::ptr_eq(t, turn))
        {
            turns.remove(conversation_id);
            drop(turns);
            // A result waiting for an earlier call's waits no more once the turn is over.
            turn.waiting.notify_waiters();
        }
    }

    pub(super) fn cancel(&self, conversation_id: &str) -> Option<Arc<Turn>> {
        let turn = guard(&self.0.turns).remove(conversation_id);
        if let Some(turn) = &turn {
            turn.cancel.cancel();
            turn.waiting.notify_waiters();
            turn.drop_entries();
        }
        for op in guard(&self.0.ops).values() {
            if op.conversation_id.as_deref() == Some(conversation_id) {
                op.cancel.cancel();
            }
        }
        turn
    }

    /// Registers a tool of the conversation. Called under the vault guard that checked the call,
    /// so a stop either came first (and the check failed) or cancels it.
    pub(super) fn start_op(&self, conversation_id: &str) -> OpGuard<'_> {
        let cancel = self.turn_token(conversation_id);
        self.register_op(Some(conversation_id), None, OpKind::Other, cancel)
    }

    /// The conversation counts as compacting until the guard drops or a stop
    /// ([`Self::is_compacting`]).
    pub(super) fn start_compaction(&self, conversation_id: &str) -> OpGuard<'_> {
        let cancel = self.turn_token(conversation_id);
        self.register_op(Some(conversation_id), None, OpKind::Compact, cancel)
    }

    pub(super) fn is_compacting(&self, conversation_id: &str) -> bool {
        guard(&self.0.ops).values().any(|op| {
            op.kind == OpKind::Compact
                && op.conversation_id.as_deref() == Some(conversation_id)
                // Stopped, so it stores nothing, but its guard has yet to drop.
                && !op.cancel.is_cancelled()
        })
    }

    /// Refused while the call runs already, so that a call with side effects (`run_command`, an
    /// MCP tool) runs once: called under the vault guard that checked the call, as is
    /// [`Self::call_running`].
    pub(super) fn start_call(
        &self,
        conversation_id: &str,
        tool_call_id: &str,
        kind: OpKind,
    ) -> AppResult<OpGuard<'_>> {
        if self.call_running(conversation_id, tool_call_id) {
            return Err(AppError::invalid(
                "tool_call_id",
                "the tool call is already running",
            ));
        }
        let cancel = self.turn_token(conversation_id);
        Ok(self.register_op(Some(conversation_id), Some(tool_call_id), kind, cancel))
    }

    pub(super) fn call_running(&self, conversation_id: &str, tool_call_id: &str) -> bool {
        guard(&self.0.ops).values().any(|op| {
            op.conversation_id.as_deref() == Some(conversation_id)
                && op.tool_call_id.as_deref() == Some(tool_call_id)
        })
    }

    /// While a stop waits for the conversation's commands, the token is cancelled already, so
    /// nothing new starts in the stopped turn.
    pub(super) fn turn_token(&self, conversation_id: &str) -> CancellationToken {
        if guard(&self.0.stopping).contains_key(conversation_id) {
            let stopped = CancellationToken::new();
            stopped.cancel();
            return stopped;
        }
        self.running(conversation_id)
            .map_or_else(CancellationToken::new, |turn| turn.cancel.child_token())
    }

    /// The lock cancels its token. Call it before the vault read of the provider, or under that
    /// read's guard, so that a lock either came first or cancels the request.
    pub fn background_op(&self) -> OpGuard<'_> {
        self.register_op(None, None, OpKind::Other, CancellationToken::new())
    }

    /// Stops the one on its way before it, at once, so that two side questions never both go on.
    /// A stop of the turn leaves it alone and the lock reaches it; [`Self::side_stop`] stops it.
    pub(super) fn start_side(&self, conversation_id: &str, question_id: u32) -> OpGuard<'_> {
        let mut ops = guard(&self.0.ops);
        for op in ops.values() {
            if op.side_of(conversation_id).is_some() {
                op.cancel.cancel();
            }
        }
        let kind = OpKind::Side {
            conversation_id: conversation_id.to_owned(),
            question_id,
        };
        self.insert_op(&mut ops, None, None, kind, CancellationToken::new())
    }

    /// Its turn goes on, and so does a newer side question that replaced it.
    pub fn side_stop(&self, conversation_id: &str, question_id: u32) {
        for op in guard(&self.0.ops).values() {
            if op.side_of(conversation_id) == Some(question_id) {
                op.cancel.cancel();
            }
        }
    }

    /// Side questions and the suggestion both.
    pub(super) fn stop_sides(&self, conversation_id: &str) {
        for op in guard(&self.0.ops).values() {
            if op.side_of(conversation_id).is_some() || op.suggests_for(conversation_id) {
                op.cancel.cancel();
            }
        }
    }

    /// Stops the suggestion on its way before it, so only the newest goes on. Stops of the
    /// turn and side questions leave it alone.
    pub(super) fn start_suggestion(&self, conversation_id: &str) -> OpGuard<'_> {
        let mut ops = guard(&self.0.ops);
        for op in ops.values() {
            if op.suggests_for(conversation_id) {
                op.cancel.cancel();
            }
        }
        let kind = OpKind::Suggestion {
            conversation_id: conversation_id.to_owned(),
        };
        self.insert_op(&mut ops, None, None, kind, CancellationToken::new())
    }

    pub fn suggestion_stop(&self, conversation_id: &str) {
        for op in guard(&self.0.ops).values() {
            if op.suggests_for(conversation_id) {
                op.cancel.cancel();
            }
        }
    }

    fn register_op(
        &self,
        conversation_id: Option<&str>,
        tool_call_id: Option<&str>,
        kind: OpKind,
        cancel: CancellationToken,
    ) -> OpGuard<'_> {
        let mut ops = guard(&self.0.ops);
        self.insert_op(&mut ops, conversation_id, tool_call_id, kind, cancel)
    }

    fn insert_op(
        &self,
        ops: &mut HashMap<u64, Op>,
        conversation_id: Option<&str>,
        tool_call_id: Option<&str>,
        kind: OpKind,
        cancel: CancellationToken,
    ) -> OpGuard<'_> {
        let id = self.0.next_op.fetch_add(1, Ordering::Relaxed);
        let ended = CancellationToken::new();
        ops.insert(
            id,
            Op {
                conversation_id: conversation_id.map(str::to_owned),
                tool_call_id: tool_call_id.map(str::to_owned),
                kind,
                cancel: cancel.clone(),
                ended: ended.clone(),
                ran: None,
            },
        );
        OpGuard {
            inner: &self.0,
            id,
            cancel,
            ended,
        }
    }

    /// Stores a result for every call without one: its tool's, when the tool has ended and the
    /// result waited for an earlier call's; a cancelled one otherwise. A stop that waits for
    /// commands ([`Self::stop_commands`]) is settled here at once: its commands get results that
    /// say they may still be running.
    pub(super) fn stop_locked(&self, v: &mut Vault, conversation_id: &str) -> Vec<AiEntryView> {
        let mut stored = Vec::new();
        let waiting = guard(&self.0.stopping).remove(conversation_id);
        if let Some(Waiting { halted, waited, .. }) = waiting {
            stored = self.settle(v, conversation_id, halted, &waited);
        }
        let halted = self.halt(conversation_id);
        stored.extend(self.settle(v, conversation_id, halted, &[]));
        stored
    }

    /// Like [`Self::stop_locked`], sharing `entries` already loaded under `v` and updating it in
    /// place with any stopped response or cancelled tool results.
    pub(super) fn stop_locked_with(
        &self,
        v: &mut Vault,
        conversation_id: &str,
        entries: &mut Entries,
    ) -> Vec<AiEntryView> {
        let mut stored = Vec::new();
        let waiting = guard(&self.0.stopping).remove(conversation_id);
        if let Some(Waiting { halted, waited, .. }) = waiting {
            stored = self.settle_with(v, conversation_id, halted, &waited, entries);
        }
        let halted = self.halt(conversation_id);
        stored.extend(self.settle_with(v, conversation_id, halted, &[], entries));
        stored
    }

    fn halt(&self, conversation_id: &str) -> Halted {
        // Taken before the cancel wakes the turn's task, which drops what streamed when its
        // request ends.
        let streamed = self.running(conversation_id).and_then(|turn| {
            guard(&turn.streamed)
                .take()
                .map(|s| (s, turn.context.connected()))
        });
        let turn = self.cancel(conversation_id);
        self.forget_file_bases(conversation_id);
        // The calls get cancelled results, which keep no verdict.
        self.forget_verdicts(conversation_id);
        Halted { turn, streamed }
    }

    /// `waited`: the `run_command` calls whose commands the stop waited for, which stored their
    /// own results meanwhile, sent too ([`Self::stop_commands`]).
    fn settle(
        &self,
        v: &mut Vault,
        conversation_id: &str,
        halted: Halted,
        waited: &[String],
    ) -> Vec<AiEntryView> {
        let mut entries = if v.is_unlocked() && find_conversation(v, conversation_id).is_ok() {
            match Entries::load(v, conversation_id) {
                Ok(entries) => Some(entries),
                Err(e) => {
                    tracing::warn!(
                        conversation_id,
                        code = ?e.code,
                        "could not load conversation entries on stop"
                    );
                    None
                }
            }
        } else {
            None
        };
        match entries.as_mut() {
            Some(entries) => self.settle_with(v, conversation_id, halted, waited, entries),
            None => {
                if let Some(turn) = halted.turn {
                    turn.end(AiTurnEndReason::Stopped);
                    tracing::info!(conversation_id, "AI turn stopped");
                }
                Vec::new()
            }
        }
    }

    fn settle_with(
        &self,
        v: &mut Vault,
        conversation_id: &str,
        Halted { turn, streamed }: Halted,
        waited: &[String],
        entries: &mut Entries,
    ) -> Vec<AiEntryView> {
        let mut stored = Vec::new();
        if v.is_unlocked() && find_conversation(v, conversation_id).is_ok() {
            if !waited.is_empty() {
                stored.extend(entries.newest_results(waited));
            }
            // A retry stopped before anything arrived leaves the reply it was to replace, which
            // says that it was cut off by itself.
            let streamed = streamed.filter(|(streamed, _)| {
                !streamed.is_blank() || turn.as_ref().is_none_or(|turn| !turn.has_cut_off())
            });
            if let Some((streamed, terminal)) = streamed {
                let entry = AiEntry::assistant(now_ms(), streamed.into_entry(terminal));
                let replaced = match &turn {
                    Some(turn) => turn.replace_cut_off(v, conversation_id),
                    None => Ok(None),
                };
                let appended = replaced.and_then(|replaced| {
                    if let Some(replaced) = replaced {
                        entries.truncate_from(&replaced);
                    }
                    append(v, conversation_id, &entry)
                });
                match appended {
                    Ok(entry_id) => {
                        stored.push(entry_view(&entry_id, &entry));
                        entries.push(entry_id, entry);
                    }
                    Err(e) => tracing::warn!(
                        conversation_id,
                        code = ?e.code,
                        "could not store the stopped response"
                    ),
                }
            }
            let mut known: HashMap<String, (ToolStatus, String)> = self
                .running_writes(conversation_id, entries)
                .into_iter()
                .chain(self.running_commands(conversation_id))
                .map(|(id, content)| (id, (ToolStatus::Cancelled, content.to_owned())))
                .collect();
            // A call whose tool has ended keeps its result.
            let mut shown = Vec::new();
            for (id, ran) in self.take_ran_of(conversation_id) {
                shown.extend(ran.shown);
                known.insert(id, (ran.status, ran.content));
            }
            match cancel_open_calls(v, conversation_id, entries, known) {
                Ok(views) => {
                    for (response, file) in shown {
                        self.0.seen.insert(conversation_id, &response, file);
                    }
                    stored.extend(views);
                }
                Err(e) => tracing::warn!(
                    conversation_id,
                    code = ?e.code,
                    "could not store cancelled tool results"
                ),
            }
        }
        if let Some(turn) = turn {
            for entry in &stored {
                turn.emit(AiTurnEvent::Entry {
                    entry: entry.clone(),
                });
            }
            turn.end(AiTurnEndReason::Stopped);
            tracing::info!(conversation_id, "AI turn stopped");
        }
        stored
    }

    /// A stop does not cut off a write that has begun.
    fn running_writes(
        &self,
        conversation_id: &str,
        entries: &Entries,
    ) -> Vec<(String, &'static str)> {
        let newest = entries.list.iter().rev().find_map(|e| match &e.body {
            EntryBody::Assistant(a) => Some(a),
            _ => None,
        });
        newest.map_or_else(Vec::new, |a| {
            a.tool_calls
                .iter()
                .filter(|c| {
                    matches!(
                        BuiltinTool::from_name(&c.name),
                        Some(BuiltinTool::EditFile | BuiltinTool::WriteFile)
                    )
                })
                .filter(|c| self.call_running(conversation_id, &c.id))
                .map(|c| (c.id.clone(), files::WRITE_STOPPED))
                .collect()
        })
    }

    /// A stop that does not wait for a command cannot tell whether it ended. A command that has
    /// ended and whose result waits for an earlier call's runs no more.
    pub(super) fn running_commands(&self, conversation_id: &str) -> Vec<(String, &'static str)> {
        guard(&self.0.ops)
            .values()
            .filter(|op| {
                op.kind == OpKind::Command
                    && op.ran.is_none()
                    && op.conversation_id.as_deref() == Some(conversation_id)
            })
            .filter_map(|op| op.tool_call_id.clone())
            .map(|id| (id, tools::COMMAND_STOP_UNCONFIRMED))
            .collect()
    }

    pub(super) fn ran(&self, op: &OpGuard<'_>, ran: Ran) {
        if let Some(op) = guard(&self.0.ops).get_mut(&op.id) {
            op.ran = Some(ran);
        }
    }

    pub(super) fn take_ran(&self, op: &OpGuard<'_>) -> Option<Ran> {
        guard(&self.0.ops)
            .get_mut(&op.id)
            .and_then(|op| op.ran.take())
    }

    fn take_ran_of(&self, conversation_id: &str) -> Vec<(String, Ran)> {
        guard(&self.0.ops)
            .values_mut()
            .filter(|op| op.conversation_id.as_deref() == Some(conversation_id))
            .filter_map(|op| Some((op.tool_call_id.clone()?, op.ran.take()?)))
            .collect()
    }

    /// The stop ends them, and waits up to [`COMMAND_STOP_WAIT`] for their calls to store results
    /// that say whether they ended. Meanwhile the conversation counts as running, and another
    /// stop, a message or the lock settles the stop at once ([`Self::stop_locked`]). Without a
    /// command, does nothing and returns `None`.
    async fn stop_commands(
        &self,
        vault: &SharedVault,
        conversation_id: &str,
    ) -> Option<Vec<AiEntryView>> {
        let id = self.0.next_op.fetch_add(1, Ordering::Relaxed);
        let ends = {
            let _v = lock(vault);
            self.running(conversation_id)?;
            let (waited, ends): (Vec<String>, Vec<CancellationToken>) = guard(&self.0.ops)
                .values()
                .filter(|op| {
                    op.kind == OpKind::Command
                        && op.conversation_id.as_deref() == Some(conversation_id)
                })
                .filter_map(|op| op.tool_call_id.clone().map(|id| (id, op.ended.clone())))
                .unzip();
            if waited.is_empty() {
                return None;
            }
            let halted = self.halt(conversation_id);
            let waiting = Waiting { id, halted, waited };
            guard(&self.0.stopping).insert(conversation_id.to_owned(), waiting);
            ends
        };
        let ended = async {
            for ended in &ends {
                ended.cancelled().await;
            }
        };
        if tokio::time::timeout(COMMAND_STOP_WAIT, ended)
            .await
            .is_err()
        {
            tracing::warn!(conversation_id, "a stopped command did not report in time");
        }
        let mut v = lock(vault);
        let waiting = {
            let mut stopping = guard(&self.0.stopping);
            match stopping.get(conversation_id) {
                Some(waiting) if waiting.id == id => stopping.remove(conversation_id),
                // Settled meanwhile by another stop, a message or the lock, and perhaps followed
                // by a newer stop, which is left to its own wait.
                _ => None,
            }
        };
        let Some(Waiting { halted, waited, .. }) = waiting else {
            return Some(Vec::new());
        };
        Some(self.settle(&mut v, conversation_id, halted, &waited))
    }

    /// A command that runs is ended first, so its result says whether it did.
    pub async fn stop(&self, vault: &SharedVault, env: &dyn AiEnv, conversation_id: &str) {
        let stored = match self.stop_commands(vault, conversation_id).await {
            Some(stored) => stored,
            None => self.stop_locked(&mut lock(vault), conversation_id),
        };
        if !stored.is_empty() {
            env.changed();
        }
    }

    /// Stops every turn and tool, and every provider request outside a turn, side questions
    /// included, so the assistant never acts behind the lock screen. Called with the vault guard,
    /// before `Vault::lock`.
    pub fn stop_all(&self, v: &mut Vault) {
        for conversation_id in self.running_conversations() {
            self.stop_locked(v, &conversation_id);
        }
        for op in guard(&self.0.ops).values() {
            op.cancel.cancel();
        }
        // File content stays in memory only while the vault is unlocked, and so do verdicts,
        // per-conversation raw flags, and fetched web pages; the stops above dropped every
        // turn's entries.
        guard(&self.0.file_bases).clear();
        guard(&self.0.restore_bases).clear();
        guard(&self.0.pending_verdicts).clear();
        guard(&self.0.no_raw_through).clear();
        guard(&self.0.answered_by).clear();
        hatoba_ai::web::clear_fetch_cache();
    }

    pub(super) fn busy(&self, conversation_id: &str) -> bool {
        self.is_running(conversation_id)
            || guard(&self.0.ops)
                .values()
                .any(|op| op.conversation_id.as_deref() == Some(conversation_id))
    }

    pub(super) fn forget_file_bases(&self, conversation_id: &str) {
        guard(&self.0.file_bases).retain(|(id, _), _| id != conversation_id);
    }

    pub(super) fn forget_verdicts(&self, conversation_id: &str) {
        guard(&self.0.pending_verdicts).retain(|(id, _), _| id != conversation_id);
    }
}

/// The time `remote_command::run` takes at most after a stop, and a moment to store the
/// result.
pub(super) const COMMAND_STOP_WAIT: Duration =
    remote_command::STOP_WAIT.saturating_add(Duration::from_secs(1));
