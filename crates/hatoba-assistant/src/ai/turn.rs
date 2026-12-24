use std::collections::HashMap;
use std::sync::Arc;

use hatoba_ai::chat::{Output, StreamEvent, stream_chat_retrying};
use hatoba_ai::entry::{
    AiEntry, AssistantEntry, EntryBody, EntryPlace, Finish, ToolCall, ToolStatus,
    fix_up_missing_results,
};
use hatoba_ai::tools::blocks::{HOST_CHANGE, note_attr};
use hatoba_core::Vault;
use hatoba_core::model::{AiConversation, Item};
use hatoba_core::sync::SharedVault;

use super::compact::{
    COMPACT_MID_TURN_INSTRUCTION, CompactFailure, compaction_before, compaction_due,
};
use super::entries::{
    CachedEntries, Entries, append, cancel_open_calls, find_conversation, title_of,
};
use super::notes::{current_notes, notes_before, pending_reverts, with_place_memories};
use super::places::{
    Place, conversation_memory_place, conversation_place_name, entry_place, host_target,
    memory_place, moved_from, moves_to, names_server, place_name, tab_local, tab_shell, tab_target,
};
use super::request::{nothing_to_send, turn_server_id};
use super::side::SideRequest;
use super::view::{conversation_view, entry_view, error_kind, error_text, stream_event};
use super::{
    AiEnv, AiManager, CutOff, EventSink, Halt, Relisted, Request, Streamed, Turn, TurnTask, guard,
    lock, unlocked,
};
use crate::dto::{
    AiEntryView, AiSendInput, AiSendStarted, AiTurnContext, AiTurnEndReason, AiTurnEvent,
};
use crate::error::{AiErrorCause, AppError, AppResult, ErrorCode};
use crate::mcp::Offer;
use crate::now_ms;

struct TurnRequest<'a> {
    conversation_id: Option<String>,
    replace: Option<&'a str>,
    text: String,
    context: AiTurnContext,
    sink: Arc<dyn EventSink>,
}

struct EditedEntry {
    entry_id: String,
    summary_before: Option<String>,
}

struct TurnPlan {
    id: String,
    notes: String,
    moved_to: Option<Place>,
    came_from: Option<EntryPlace>,
    created: Option<AiConversation>,
    edit: Option<EditedEntry>,
}

struct OpenedTurn {
    turn: Arc<Turn>,
    plan: TurnPlan,
    cached: Option<CachedEntries>,
}

const MAX_CONSECUTIVE_DUPLICATE_CALL_RESPONSES: u8 = 3;

enum AfterOffer {
    Compact { opened: OpenedTurn },
    Committed { started: AiSendStarted },
}

impl AiManager {
    /// The context is compacted before the message is stored when it and the message together
    /// would pass 90% of the usable window, so the summary (where `context_start` moves) comes
    /// before the message and the request carries both.
    pub async fn send(
        &self,
        vault: &SharedVault,
        env: Arc<dyn AiEnv>,
        input: AiSendInput,
        sink: Arc<dyn EventSink>,
    ) -> AppResult<(AiSendStarted, TurnTask)> {
        let AiSendInput {
            conversation_id,
            text,
            context,
        } = input;
        let request = TurnRequest {
            conversation_id,
            replace: None,
            text,
            context,
            sink,
        };
        self.start_turn(vault, env, request).await
    }

    /// Entries are written once, so the edited text becomes a new entry. A `context_start` that
    /// pointed at a deleted entry moves to the newest remaining summary (or is cleared).
    #[expect(
        clippy::too_many_arguments,
        reason = "the command's own arguments, plus the vault, the app and the channel"
    )]
    pub async fn edit_resend(
        &self,
        vault: &SharedVault,
        env: Arc<dyn AiEnv>,
        conversation_id: String,
        entry_id: &str,
        text: String,
        context: AiTurnContext,
        sink: Arc<dyn EventSink>,
    ) -> AppResult<(AiSendStarted, TurnTask)> {
        let request = TurnRequest {
            conversation_id: Some(conversation_id),
            replace: Some(entry_id),
            text,
            context,
            sink,
        };
        self.start_turn(vault, env, request).await
    }

    async fn start_turn(
        &self,
        vault: &SharedVault,
        env: Arc<dyn AiEnv>,
        request: TurnRequest<'_>,
    ) -> AppResult<(AiSendStarted, TurnTask)> {
        let TurnRequest {
            conversation_id,
            replace,
            text,
            context,
            sink,
        } = request;
        if text.trim().is_empty() {
            return Err(AppError::invalid("text", "The message is empty."));
        }
        let opened = self.open_turn(
            vault,
            env.as_ref(),
            conversation_id,
            replace,
            &text,
            context,
            sink,
        )?;
        // The panel learns a new conversation's id before the servers start, so a stop meanwhile
        // names its turn, as for a conversation it knows.
        if opened.plan.created.is_some() {
            opened.turn.emit(AiTurnEvent::Opened {
                conversation_id: opened.plan.id.clone(),
            });
        }

        // The servers whose tools the message's requests use start, and list them again after
        // `tools/list_changed`, before the message is stored, which lists them. A server that
        // fails has no tools, as for any request.
        let offer = self
            .0
            .mcp
            .offer(vault, &opened.turn.context, &opened.turn.cancel)
            .await;

        let id = opened.plan.id.clone();
        let turn = opened.turn.clone();
        // An edit deletes its message and the entries after it only now, so a stop while the
        // servers started leaves them. When no compaction is due, the message commits under the
        // same vault guard without re-reading the conversation.
        let started = match self.prepare_or_commit(vault, env.as_ref(), opened, &offer, &text) {
            Ok(AfterOffer::Committed { started }) => started,
            Ok(AfterOffer::Compact { opened }) => {
                // The summary is stored before the message, so the message stays in the
                // context. A failed compaction is logged and the message goes anyway: the
                // request may still fit, and if it does not, the provider's error says so. A
                // stop meanwhile is checked below.
                if let Err(CompactFailure::Failed { .. }) = self
                    .compact_before(vault, env.as_ref(), &id, &turn, &offer, false)
                    .await
                {
                    tracing::warn!(conversation_id = %id, "AI message sent without compaction");
                }
                match self.commit_user_message(vault, env.as_ref(), opened, &offer, &text) {
                    Ok(committed) => committed,
                    Err(e) => {
                        // Stopped, locked or deleted meanwhile: the turn cannot go on.
                        self.abort_turn(&id, &turn);
                        return Err(e);
                    }
                }
            }
            Err(e) => {
                self.abort_turn(&id, &turn);
                return Err(e);
            }
        };
        if replace.is_some() {
            tracing::info!(conversation_id = %id, "AI message edited; turn started");
        } else {
            tracing::info!(conversation_id = %id, "AI turn started");
        }
        Ok((started, self.task(vault.clone(), env, id, turn, None)))
    }

    fn abort_turn(&self, conversation_id: &str, turn: &Arc<Turn>) {
        turn.end(AiTurnEndReason::Stopped);
        self.forget(conversation_id, turn);
    }

    /// The move and where the entries before the message came from are stored with the message,
    /// and a new conversation is created with it under the id registered here: a stop while the
    /// MCP servers start or the context is compacted stores no message, so it leaves no empty
    /// conversation.
    #[expect(
        clippy::too_many_arguments,
        reason = "the pieces of start_turn, which owns them"
    )]
    fn open_turn(
        &self,
        vault: &SharedVault,
        env: &dyn AiEnv,
        conversation_id: Option<String>,
        replace: Option<&str>,
        text: &str,
        context: AiTurnContext,
        sink: Arc<dyn EventSink>,
    ) -> AppResult<OpenedTurn> {
        let server_id = turn_server_id(env, &context);
        let mut stored = false;
        let result = (|| {
            let mut v = unlocked(vault)?;
            let (plan, cancelled, cached) = match conversation_id {
                Some(id) => {
                    self.open_existing_conversation(&mut v, id, replace, &context, &mut stored)?
                }
                None => (open_new_conversation(&v, text, &context), Vec::new(), None),
            };
            let turn = self.register(&plan.id, context, server_id, sink, None);
            // The panel stopped listening to the previous turn's channel, so the entries the stop
            // stored reach it on this one.
            for entry in cancelled {
                turn.emit(AiTurnEvent::Entry { entry });
            }
            Ok(OpenedTurn { turn, plan, cached })
        })();
        if stored {
            env.changed();
        }
        result
    }

    fn open_existing_conversation(
        &self,
        v: &mut Vault,
        id: String,
        replace: Option<&str>,
        context: &AiTurnContext,
        stored: &mut bool,
    ) -> AppResult<(TurnPlan, Vec<AiEntryView>, Option<CachedEntries>)> {
        let conversation = find_conversation(v, &id)?;
        self.not_reverting(&id)?;
        let mut entries = Entries::load(v, &id)?;
        // Checked before the stop, so a refused edit leaves the turn running.
        let edit = match replace {
            Some(entry_id) => Some(edited_entry_from(&entries, entry_id)?),
            None => None,
        };
        let mut cancelled = self.stop_locked_with(v, &id, &mut entries);
        *stored |= !cancelled.is_empty();
        let stamp = v.ai_entries_stamp();
        // The entries before the new message, and the host the context came from before
        // the entries an edit deletes, as their earliest host_change note names it.
        let mut came_from = None;
        // Where the entries before the message came from, which it records: where the
        // conversation is, or for an edit, what the edited message recorded.
        let mut recorded = Some(entry_place(&conversation));
        let mut earlier_len = entries.list.len();
        if let Some(edit) = &edit {
            recorded = None;
            if let Some(at) = entries.ids.iter().position(|e| e == &edit.entry_id) {
                if let EntryBody::User {
                    came_from: edited, ..
                } = &entries.list[at].body
                {
                    recorded.clone_from(edited);
                }
                came_from = entries.list[at..].iter().find_map(|e| match &e.body {
                    EntryBody::User { text, .. } => note_attr(text, HOST_CHANGE, "from"),
                    _ => None,
                });
                earlier_len = at;
            }
            // What the stop stored came after the edited message, which goes with it
            // once the MCP servers run ([`delete_edited`]).
            cancelled.clear();
        }
        let earlier = &entries.list[..earlier_len];
        let noted = came_from.is_some();
        // The next message moves the conversation to the tab's host, or to its
        // quick-connect target, which is no saved host, so the conversation records the
        // target instead. On the home tab it stays where it was.
        let target = tab_target(context);
        let local = tab_local(context);
        let moves = moves_to(
            &conversation,
            context.host_id.as_deref(),
            target.as_ref(),
            local.as_deref(),
        );
        let mut moved_to = None;
        if moves {
            if came_from.is_none() {
                came_from = moved_from(
                    v,
                    &conversation,
                    context.host_id.as_deref(),
                    target.as_ref(),
                );
            }
            moved_to = Some(Place {
                host_id: context.host_id.clone(),
                quick_target: target,
                local,
            });
        }
        let (host_id, quick_target, local) = match &moved_to {
            Some(place) => (&place.host_id, &place.quick_target, &place.local),
            None => (
                &conversation.host_id,
                &conversation.quick_target,
                &conversation.local,
            ),
        };
        // An edit keeps the move the deleted messages noted, unless the note names the
        // server the message goes from under its other name: a target and the saved host
        // with its address, port, and user.
        let here = host_id
            .as_deref()
            .and_then(|id| host_target(v, id))
            .or_else(|| quick_target.clone());
        if noted
            && let (Some(from), Some(here)) = (&came_from, &here)
            && names_server(v, from, here)
        {
            came_from = None;
        }
        let host_now = place_name(
            v,
            host_id.as_deref(),
            quick_target.as_ref(),
            local.as_deref(),
        );
        let place = memory_place(
            v,
            host_id.as_deref(),
            quick_target.as_ref(),
            local.as_deref(),
        );
        let reverts = pending_reverts(v, &id, &entries.ids[..earlier_len], earlier);
        let notes = notes_before(
            v,
            earlier,
            came_from.as_deref(),
            (host_now.as_deref(), place.as_ref()),
            context,
            &reverts,
        );
        Ok((
            TurnPlan {
                id,
                notes,
                moved_to,
                came_from: recorded,
                created: None,
                edit,
            },
            cancelled,
            Some(CachedEntries::from_parts(entries, stamp)),
        ))
    }

    fn prepare_or_commit(
        &self,
        vault: &SharedVault,
        env: &dyn AiEnv,
        opened: OpenedTurn,
        offer: &Arc<Offer>,
        text: &str,
    ) -> AppResult<AfterOffer> {
        let mut changed = false;
        let result = self.prepare_or_commit_locked(vault, opened, offer, text, &mut changed);
        if changed {
            env.changed();
        }
        result
    }

    fn prepare_or_commit_locked(
        &self,
        vault: &SharedVault,
        mut opened: OpenedTurn,
        offer: &Arc<Offer>,
        text: &str,
        changed: &mut bool,
    ) -> AppResult<AfterOffer> {
        let mut v = unlocked(vault)?;
        if opened.turn.cancel.is_cancelled() {
            return Err(stopped_before_send());
        }
        if opened.plan.created.is_some() {
            let started = self.commit_user_message_locked(&mut v, opened, offer, text, None)?;
            *changed = true;
            return Ok(AfterOffer::Committed { started });
        }
        let id = opened.plan.id.clone();
        let was_fresh = opened
            .cached
            .as_ref()
            .is_some_and(|c| c.stamp == v.ai_entries_stamp());
        if let Some(edit) = &opened.plan.edit {
            delete_edited(&mut v, &id, &edit.entry_id, edit.summary_before.as_deref())?;
            // The deleted entries held what the model read of files.
            self.0.seen.forget(&id);
            *changed = true;
            if was_fresh {
                let stamp = v.ai_entries_stamp();
                if let Some(cached) = opened.cached.as_mut() {
                    cached.truncate_from(&edit.entry_id, stamp);
                }
            } else {
                opened.cached = None;
            }
        }
        let conversation = find_conversation(&v, &id)?;
        let cached = match opened.cached.take() {
            Some(mut cached) => {
                cached.sync(&v, &id)?;
                cached
            }
            None => CachedEntries::load(&v, &id)?,
        };
        if opened.plan.edit.is_some() {
            self.keep_no_raw_within(&id, cached.entries.ids.last().map(String::as_str));
        }
        let from = cached
            .entries
            .context_from(conversation.context_start.as_deref());
        let entries = &cached.entries.list[from..];
        let current = current_notes(
            &v,
            &opened.turn.context,
            opened.turn.server_id.as_deref(),
            entries,
            offer,
        );
        let compact = compaction_before(
            &v,
            &opened.turn.context,
            entries,
            &format!("{}{current}{text}", opened.plan.notes),
        );
        if compact {
            // The compaction reads them through the turn, and the message takes them back.
            opened.turn.seed_entries(cached);
            return Ok(AfterOffer::Compact { opened });
        }
        let started = self.commit_user_message_locked(
            &mut v,
            opened,
            offer,
            text,
            Some((conversation, cached, current)),
        )?;
        *changed = true;
        Ok(AfterOffer::Committed { started })
    }

    fn commit_user_message(
        &self,
        vault: &SharedVault,
        env: &dyn AiEnv,
        opened: OpenedTurn,
        offer: &Arc<Offer>,
        text: &str,
    ) -> AppResult<AiSendStarted> {
        let committed = {
            let mut v = unlocked(vault)?;
            // Stopped, or replaced by a newer message, while the servers started or the context
            // was compacted: the message is not stored, and a new conversation is not created.
            // Checked under the guard a stop takes, like every write.
            if opened.turn.cancel.is_cancelled() {
                return Err(stopped_before_send());
            }
            self.commit_user_message_locked(&mut v, opened, offer, text, None)?
        };
        env.changed();
        Ok(committed)
    }

    fn commit_user_message_locked(
        &self,
        v: &mut Vault,
        opened: OpenedTurn,
        offer: &Arc<Offer>,
        text: &str,
        preloaded: Option<(AiConversation, CachedEntries, String)>,
    ) -> AppResult<AiSendStarted> {
        let OpenedTurn {
            turn,
            plan:
                TurnPlan {
                    id,
                    notes,
                    moved_to,
                    came_from,
                    created,
                    ..
                },
            mut cached,
        } = opened;
        let is_new = created.is_some();
        let (mut conversation, mut cached, current) = match preloaded {
            Some((conversation, cached, current)) => (conversation, cached, Some(current)),
            None => {
                let conversation = match created {
                    Some(conversation) => {
                        v.put(Some(&id), Item::AiConversation(conversation.clone()))?;
                        conversation
                    }
                    None => find_conversation(v, &id)?,
                };
                let cached = if is_new {
                    CachedEntries::from_parts(Entries::empty(), v.ai_entries_stamp())
                } else {
                    match cached.take().or_else(|| turn.take_entries()) {
                        Some(mut c) => {
                            c.sync(v, &id)?;
                            c
                        }
                        None => CachedEntries::load(v, &id)?,
                    }
                };
                (conversation, cached, None)
            }
        };
        // What the context does not show as it is now, read after a compaction, whose summary
        // starts with it. Also the memories of where the message is, which a summary of where the
        // conversation was can leave out.
        let (current, notes) = {
            let place = match &moved_to {
                Some(to) => memory_place(
                    v,
                    to.host_id.as_deref(),
                    to.quick_target.as_ref(),
                    to.local.as_deref(),
                ),
                None => conversation_memory_place(v, &conversation),
            };
            let notes = with_place_memories(v, &cached.entries.list, &notes, place.as_ref());
            let current = current.unwrap_or_else(|| {
                let from = cached
                    .entries
                    .context_from(conversation.context_start.as_deref());
                let entries = &cached.entries.list[from..];
                let server_id = turn.server_id.as_deref();
                current_notes(v, &turn.context, server_id, entries, offer)
            });
            // Names resolve through the tools the model was told of, which this message lists (or
            // an earlier one, unchanged), until a search finds others; the turn's requests change
            // them no more.
            self.0.mcp.record_offer(&id, Arc::clone(offer));
            (current, notes)
        };
        // Hatoba's notes come before what the panel sent.
        let text = format!("{notes}{current}{text}");
        let entry = match came_from {
            Some(came_from) => AiEntry::user_from(now_ms(), text, came_from),
            None => AiEntry::user(now_ms(), text),
        };
        let entry_id = append(v, &id, &entry)?;
        let user_entry = entry_view(&entry_id, &entry);
        cached.push(entry_id, entry, v.ai_entries_stamp());
        turn.seed_entries(cached);
        let before = conversation.clone();
        // The conversation keeps the level of its last message.
        conversation.effort = turn.context.effort.map(Into::into);
        if let Some(place) = moved_to {
            conversation.host_id = place.host_id;
            conversation.quick_target = place.quick_target;
            conversation.local = place.local;
            // The move's note named the server a fork's copies came from.
            conversation.origin = None;
        }
        if conversation != before {
            v.put(Some(&id), Item::AiConversation(conversation.clone()))?;
        }
        Ok(AiSendStarted {
            conversation: conversation_view(v, &id, &conversation),
            user_entry,
        })
    }

    /// A conversation that ends with the model's answer has nothing to retry: the request would
    /// end with an assistant message, which newer models reject as a prefill. A reply that was
    /// cut off is left out of the request for the same reason, and what comes takes its place.
    ///
    /// The turn first compacts a context that would pass 90% of the usable window, as
    /// [`Self::send`] does before a new message (retrying with a model whose window is smaller,
    /// say), unless the context ends with a summary, so it never compacts twice in a row. The
    /// messages being retried are stored already and a summary can only follow them, so they are
    /// part of what it summarizes.
    pub fn retry(
        &self,
        vault: &SharedVault,
        env: Arc<dyn AiEnv>,
        conversation_id: String,
        context: AiTurnContext,
        sink: Arc<dyn EventSink>,
    ) -> AppResult<TurnTask> {
        let server_id = turn_server_id(env.as_ref(), &context);
        let mut stored = false;
        let registered = self.open_retry_locked(
            vault,
            &conversation_id,
            context,
            server_id,
            sink,
            &mut stored,
        );
        if stored {
            env.changed();
        }
        let (turn, compact) = registered?;
        tracing::info!(conversation_id = %conversation_id, "AI turn retried");
        Ok(self.task(vault.clone(), env, conversation_id, turn, Some(compact)))
    }

    fn open_retry_locked(
        &self,
        vault: &SharedVault,
        conversation_id: &str,
        context: AiTurnContext,
        server_id: Option<String>,
        sink: Arc<dyn EventSink>,
        stored: &mut bool,
    ) -> AppResult<(Arc<Turn>, bool)> {
        let mut v = unlocked(vault)?;
        let mut conversation = find_conversation(&v, conversation_id)?;
        self.not_reverting(conversation_id)?;
        let mut entries = Entries::load(&v, conversation_id)?;
        let cancelled = self.stop_locked_with(&mut v, conversation_id, &mut entries);
        *stored = !cancelled.is_empty();
        let cut_off = entries.cut_off_reply();
        if let Some(entry_id) = &cut_off {
            entries.truncate_from(entry_id);
        }
        let from = entries.context_from(conversation.context_start.as_deref());
        if nothing_to_send(&entries.list[from..]) {
            return Err(AppError::invalid(
                "conversation_id",
                "nothing to retry: the conversation ends with the model's answer",
            ));
        }
        if cut_off.is_some() {
            self.keep_no_raw_within(conversation_id, entries.ids.last().map(String::as_str));
        }
        // A retry at another level is the one the conversation used last, as for a new message.
        let effort = context.effort.map(Into::into);
        if conversation.effort != effort {
            conversation.effort = effort;
            v.put(
                Some(conversation_id),
                Item::AiConversation(conversation.clone()),
            )?;
            *stored = true;
        }
        let compact = compaction_before(&v, &context, &entries.list[from..], "");
        let cached = CachedEntries::from_parts(entries, v.ai_entries_stamp());
        let turn = self.register(conversation_id, context, server_id, sink, Some(cached));
        for entry in cancelled {
            turn.emit(AiTurnEvent::Entry { entry });
        }
        *guard(&turn.cut_off) = cut_off.map(|entry_id| CutOff {
            entry_id,
            shown: true,
        });
        Ok((turn, compact))
    }

    /// `retry`: for a retry, whether the conversation is compacted first.
    fn task(
        &self,
        vault: SharedVault,
        env: Arc<dyn AiEnv>,
        conversation_id: String,
        turn: Arc<Turn>,
        retry: Option<bool>,
    ) -> TurnTask {
        let manager = self.clone();
        Box::pin(async move {
            let compacted = if retry == Some(true) {
                let offer = manager
                    .0
                    .mcp
                    .offer(&vault, &turn.context, &turn.cancel)
                    .await;
                manager
                    .compact_before(&vault, env.as_ref(), &conversation_id, &turn, &offer, true)
                    .await
            } else {
                Ok(())
            };
            let reason = match compacted {
                Err(CompactFailure::Stopped) => AiTurnEndReason::Stopped,
                // As for a new message: the request may still fit, and if it does not, the
                // provider's error says so.
                Ok(()) | Err(CompactFailure::Failed { .. }) => {
                    if compacted.is_err() {
                        tracing::warn!(
                            conversation_id = %conversation_id,
                            "AI turn retried without compaction"
                        );
                    }
                    if retry.is_some() {
                        manager.relist(&vault, &conversation_id, &turn).await;
                    }
                    manager
                        .turn_loop(&vault, env.as_ref(), &conversation_id, &turn)
                        .await
                }
            };
            turn.finish(reason);
            manager.forget(&conversation_id, &turn);
            tracing::info!(conversation_id = %conversation_id, ?reason, "AI turn ended");
        })
    }

    /// Tells a retried turn what changed since the message that has no answer yet: an MCP tool or a
    /// skill turned on or off, the day, the model, the connection, the instructions or the host's
    /// notes.
    async fn relist(&self, vault: &SharedVault, conversation_id: &str, turn: &Turn) {
        let offer = self.0.mcp.offer(vault, &turn.context, &turn.cancel).await;
        let v = lock(vault);
        if turn.cancel.is_cancelled() || !v.is_unlocked() {
            return;
        }
        // The turn's first request reports a conversation that cannot be read.
        let Ok(conversation) = find_conversation(&v, conversation_id) else {
            return;
        };
        let relisted = turn.with_entries(&v, conversation_id, |cached| {
            let entries = &cached.entries;
            let from = entries.context_from(conversation.context_start.as_deref());
            // Another device's answer can have come meanwhile.
            if nothing_to_send(&entries.list[from..]) {
                return Ok(None);
            }
            let notes = current_notes(
                &v,
                &turn.context,
                turn.server_id.as_deref(),
                &entries.list[from..],
                &offer,
            );
            Ok(entries
                .ids
                .last()
                .filter(|_| !notes.is_empty())
                .map(|after| Relisted {
                    after: after.clone(),
                    notes: Arc::new(AiEntry::user(now_ms(), notes.trim_end())),
                }))
        });
        if let Ok(relisted) = relisted {
            *guard(&turn.relisted) = relisted;
            // Also when the context shows this offer: an earlier retry may have shown another.
            self.0.mcp.record_offer(conversation_id, offer);
        }
    }

    async fn turn_loop(
        &self,
        vault: &SharedVault,
        env: &dyn AiEnv,
        conversation_id: &str,
        turn: &Turn,
    ) -> AiTurnEndReason {
        let mut duplicate_call_responses: u8 = 0;
        loop {
            let offer = self.0.mcp.offer(vault, &turn.context, &turn.cancel).await;
            let request = match self.prepare(vault, env, conversation_id, turn) {
                Ok(request) => request,
                Err(halt) => return halted(turn, conversation_id, halt),
            };
            // Every call so far has a result now, so no approval card waits on a read or a verdict.
            self.forget_file_bases(conversation_id);
            self.forget_verdicts(conversation_id);
            if compaction_due(&request) {
                match self
                    .try_mid_turn_compact(vault, env, conversation_id, turn, request, &offer)
                    .await
                {
                    Ok(()) => continue,
                    Err(reason) => return reason,
                }
            }
            // Calls map back through the names the model was told of: by the newest message's list,
            // a retry's or the latest search, which record their own, so a name the model read
            // keeps meaning that tool when servers change mid-turn. A turn after a restart or the
            // lock, which forget them, records these, so names never resolve through every server
            // running on the device.
            if !self.0.mcp.has_offer(conversation_id) {
                self.0.mcp.record_offer(conversation_id, offer);
            }
            let response = match self
                .stream_request(vault, env, conversation_id, turn, &request)
                .await
            {
                Ok(response) => response,
                Err(reason) => return reason,
            };
            let finish = response.finish;
            // The frontend handles calls only after `done { tool_calls }`; calls of a response that
            // was cut off or declined get cancelled results before the next request.
            let wants_results = finish == Finish::ToolCalls && !response.tool_calls.is_empty();
            // Neither text nor calls, such as a reply of reasoning only: no answer.
            let empty = response.text.trim().is_empty() && response.tool_calls.is_empty();
            // The part a retry asked for again stays: no answer is nothing to put in its place.
            if empty && turn.shows_cut_off() {
                return end_reason(finish, empty);
            }
            let (entry_id, all_duplicate) =
                match self.store_response(vault, env, conversation_id, turn, response) {
                    Ok(stored) => stored,
                    Err(halt) => return halted(turn, conversation_id, halt),
                };
            if !wants_results {
                return end_reason(finish, empty);
            }
            if all_duplicate {
                duplicate_call_responses += 1;
                if duplicate_call_responses >= MAX_CONSECUTIVE_DUPLICATE_CALL_RESPONSES {
                    return halted(
                        turn,
                        conversation_id,
                        Halt::Failed(
                            "The model repeated duplicate tool call IDs too many times.".into(),
                        ),
                    );
                }
            } else {
                duplicate_call_responses = 0;
            }
            if let Err(halt) = wait_for_results(vault, conversation_id, turn, &entry_id).await {
                return halted(turn, conversation_id, halt);
            }
        }
    }

    async fn try_mid_turn_compact(
        &self,
        vault: &SharedVault,
        env: &dyn AiEnv,
        conversation_id: &str,
        turn: &Turn,
        request: Request,
        offer: &Arc<Offer>,
    ) -> Result<(), AiTurnEndReason> {
        let compact = {
            let v = lock(vault);
            if turn.cancel.is_cancelled() || !v.is_unlocked() {
                return Err(AiTurnEndReason::Stopped);
            }
            SideRequest {
                keeps_last_reply: true,
                ..SideRequest::compact(
                    &v,
                    &turn.context,
                    turn.server_id.as_deref(),
                    request,
                    COMPACT_MID_TURN_INSTRUCTION,
                )
            }
        };
        match self
            .auto_compact(vault, env, conversation_id, turn, compact, offer)
            .await
        {
            Ok(()) => Ok(()),
            Err(CompactFailure::Stopped) => Err(AiTurnEndReason::Stopped),
            Err(CompactFailure::Failed {
                status,
                message,
                cause,
            }) => {
                turn.emit(AiTurnEvent::Error {
                    status,
                    message,
                    cause,
                });
                Err(AiTurnEndReason::Error)
            }
        }
    }

    async fn stream_request(
        &self,
        vault: &SharedVault,
        env: &dyn AiEnv,
        conversation_id: &str,
        turn: &Turn,
        request: &Request,
    ) -> Result<AssistantEntry, AiTurnEndReason> {
        turn.emit(AiTurnEvent::RequestStarted);
        *guard(&turn.streamed) = Some(Streamed {
            provider_id: request.provider_id.clone(),
            model_id: request.model.id.clone(),
            text: String::new(),
            tool_calls: Vec::new(),
            shell: tab_shell(&turn.context),
        });
        let result = {
            let mut forward = |event: StreamEvent| {
                if let Some(streamed) = guard(&turn.streamed).as_mut() {
                    match &event {
                        StreamEvent::Text(delta) => streamed.text.push_str(delta),
                        StreamEvent::ToolCall(call) => streamed.tool_calls.push(call.clone()),
                        _ => {}
                    }
                    if !streamed.is_blank() {
                        turn.hide_cut_off();
                    }
                }
                if matches!(event, StreamEvent::RawIgnored) {
                    self.note_raw_ignored(conversation_id, request.last_entry_id.as_deref());
                }
                if let Some(event) = stream_event(event) {
                    turn.emit(event);
                }
            };
            stream_chat_retrying(
                &|| self.route(vault, request),
                &request.chat(),
                Output::Shown,
                &turn.cancel,
                &mut forward,
            )
            .await
        };
        // A complete response stays in `streamed` until it is stored, so a stop before that keeps
        // it.
        let failure = match result {
            Ok(response) => return Ok(response),
            Err(failure) => failure,
        };
        match self.store_broken_off(vault, env, conversation_id, turn) {
            Ok(()) => {}
            Err(Halt::Failed(_)) => {
                tracing::warn!(conversation_id, "could not store the reply that broke off");
            }
            Err(halt) => return Err(halted(turn, conversation_id, halt)),
        }
        tracing::warn!(
            conversation_id,
            kind = error_kind(&failure.error),
            status = ?failure.error.status(),
            "AI request failed"
        );
        turn.emit(AiTurnEvent::Error {
            status: failure.error.status(),
            message: error_text(&failure.error),
            cause: failure.cause.into(),
        });
        Err(AiTurnEndReason::Error)
    }

    /// Stores what the user saw of a reply whose request failed as a stop does: `interrupted`,
    /// with a cancelled result for each of its calls, none of which ran. Its `finish` tells it
    /// from a stop.
    fn store_broken_off(
        &self,
        vault: &SharedVault,
        env: &dyn AiEnv,
        conversation_id: &str,
        turn: &Turn,
    ) -> Result<(), Halt> {
        {
            let mut v = lock(vault);
            // The stop took and stored it.
            if turn.cancel.is_cancelled() || !v.is_unlocked() {
                return Err(Halt::Stopped);
            }
            let streamed = guard(&turn.streamed).take();
            let Some(streamed) = streamed.filter(|s| !s.is_blank()) else {
                return Ok(());
            };
            let response = AssistantEntry {
                finish: Finish::Length,
                ..streamed.into_entry(turn.context.connected())
            };
            turn.replace_cut_off(&mut v, conversation_id)?;
            let mut cached = turn.synced_entries(&v, conversation_id)?;
            let entry = AiEntry::assistant(now_ms(), response);
            let entry_id = append(&mut v, conversation_id, &entry)?;
            turn.emit(AiTurnEvent::Entry {
                entry: entry_view(&entry_id, &entry),
            });
            cached.entries.push(entry_id, entry);
            let results =
                cancel_open_calls(&mut v, conversation_id, &mut cached.entries, HashMap::new())?;
            for entry in results {
                turn.emit(AiTurnEvent::Entry { entry });
            }
        }
        env.changed();
        Ok(())
    }

    /// Stored under the vault guard, so the `entry` and `done` events keep the store's order
    /// against a concurrent stop.
    ///
    /// Calls that share their id with another call of the response cannot be told apart by their
    /// results (a result answers the first open call with its id), so none of them runs: each
    /// gets an error result here, sent before `done` so the frontend never handles them.
    fn store_response(
        &self,
        vault: &SharedVault,
        env: &dyn AiEnv,
        conversation_id: &str,
        turn: &Turn,
        response: AssistantEntry,
    ) -> Result<(String, bool), Halt> {
        // The next message is noted when a terminal came or went, or it has another local shell.
        let response = AssistantEntry {
            terminal: Some(turn.context.connected()),
            shell: tab_shell(&turn.context),
            ..response
        };
        let finish = response.finish;
        let shared = shared_call_ids(&response.tool_calls);
        let all_duplicate =
            !response.tool_calls.is_empty() && shared.len() == response.tool_calls.len();
        let entry_id = {
            let mut v = lock(vault);
            if turn.cancel.is_cancelled() || !v.is_unlocked() {
                return Err(Halt::Stopped);
            }
            // Stored whole now, so a stop no longer stores the part that streamed.
            guard(&turn.streamed).take();
            let entry = Arc::new(AiEntry::assistant(now_ms(), response));
            turn.replace_cut_off(&mut v, conversation_id)?;
            let before = v.ai_entries_stamp();
            let entry_id = append(&mut v, conversation_id, &entry)?;
            let after = v.ai_entries_stamp();
            turn.record_appended_entry(before, entry_id.clone(), Arc::clone(&entry), after);
            *guard(&turn.response) = Some(entry_id.clone());
            turn.emit(AiTurnEvent::Entry {
                entry: entry_view(&entry_id, &entry),
            });
            for (id, count) in shared {
                let result = Arc::new(AiEntry::tool(
                    now_ms(),
                    id.as_str(),
                    ToolStatus::Error,
                    format!(
                        "The call did not run: {count} tool calls of this response have the id \
                         \"{id}\", and each call needs an id of its own."
                    ),
                ));
                let before = v.ai_entries_stamp();
                let result_id = append(&mut v, conversation_id, &result)?;
                let after = v.ai_entries_stamp();
                turn.record_appended_entry(before, result_id.clone(), Arc::clone(&result), after);
                turn.emit(AiTurnEvent::Entry {
                    entry: entry_view(&result_id, &result),
                });
            }
            turn.emit(AiTurnEvent::Done {
                finish: finish.into(),
            });
            entry_id
        };
        env.changed();
        Ok((entry_id, all_duplicate))
    }
}

fn open_new_conversation(v: &Vault, text: &str, context: &AiTurnContext) -> TurnPlan {
    let created = AiConversation {
        title: title_of(text),
        host_id: context.host_id.clone(),
        quick_target: tab_target(context),
        local: tab_local(context),
        origin: None,
        pinned: false,
        context_start: None,
        effort: context.effort.map(Into::into),
        created_at: now_ms(),
        updated_at: 0,
    };
    let id = hatoba_core::new_id();
    let host_now = conversation_place_name(v, &created);
    let place = conversation_memory_place(v, &created);
    let notes = notes_before(
        v,
        &[],
        None,
        (host_now.as_deref(), place.as_ref()),
        context,
        &[],
    );
    TurnPlan {
        id,
        notes,
        moved_to: None,
        came_from: Some(EntryPlace::default()),
        created: Some(created),
        edit: None,
    }
}

fn stopped_before_send() -> AppError {
    AppError::new(
        ErrorCode::Cancelled,
        "the message was stopped before it was sent",
    )
}

fn end_reason(finish: Finish, empty: bool) -> AiTurnEndReason {
    match finish {
        Finish::Length => AiTurnEndReason::Length,
        Finish::Refused => AiTurnEndReason::Refused,
        Finish::Stop | Finish::ToolCalls if empty => AiTurnEndReason::Empty,
        Finish::Stop | Finish::ToolCalls => AiTurnEndReason::Completed,
    }
}

pub(super) async fn wait_for_results(
    vault: &SharedVault,
    conversation_id: &str,
    turn: &Turn,
    entry_id: &str,
) -> Result<(), Halt> {
    loop {
        let notified = turn.results.notified();
        tokio::pin!(notified);
        // Registered before the check, so a result stored in between still wakes the turn.
        notified.as_mut().enable();
        {
            let v = lock(vault);
            if turn.cancel.is_cancelled() || !v.is_unlocked() {
                return Err(Halt::Stopped);
            }
            let done = turn.with_appended_entries(
                &v,
                conversation_id,
                || Entries::load_from(&v, conversation_id, entry_id),
                |entries| {
                    Ok(entries
                        .entry_index(entry_id)
                        .map(|at| fix_up_missing_results(&entries.list[at..]).is_empty()))
                },
            )?;
            match done {
                Some(true) => return Ok(()),
                Some(false) => {}
                None => {
                    return Err(Halt::Failed(
                        "The model's response is no longer stored.".into(),
                    ));
                }
            }
        }
        tokio::select! {
            () = turn.cancel.cancelled() => return Err(Halt::Stopped),
            () = notified.as_mut() => {}
        }
    }
}

fn halted(turn: &Turn, conversation_id: &str, halt: Halt) -> AiTurnEndReason {
    match halt {
        Halt::Stopped => AiTurnEndReason::Stopped,
        Halt::Idle => AiTurnEndReason::Completed,
        Halt::Failed(message) => {
            tracing::warn!(conversation_id, "AI turn could not continue");
            turn.emit(AiTurnEvent::Error {
                status: None,
                message,
                cause: AiErrorCause::Other,
            });
            AiTurnEndReason::Error
        }
    }
}

fn shared_call_ids(calls: &[ToolCall]) -> Vec<(String, usize)> {
    let count = |id: &str| calls.iter().filter(|c| c.id == id).count();
    calls
        .iter()
        .map(|c| (c.id.clone(), count(&c.id)))
        .filter(|(_, n)| *n > 1)
        .collect()
}

fn edited_entry_from(entries: &Entries, entry_id: &str) -> AppResult<EditedEntry> {
    let Some(at) = entries.ids.iter().position(|id| id == entry_id) else {
        return Err(AppError::not_found("message"));
    };
    if !matches!(entries.list[at].body, EntryBody::User { .. }) {
        return Err(AppError::invalid(
            "entry_id",
            "Only your own messages can be edited.",
        ));
    }
    let summary_before = entries.ids[..at]
        .iter()
        .zip(&entries.list[..at])
        .rev()
        .find(|(_, e)| matches!(e.body, EntryBody::Summary { .. }))
        .map(|(id, _)| id.clone());
    Ok(EditedEntry {
        entry_id: entry_id.to_owned(),
        summary_before,
    })
}

/// Done once the MCP servers run, just before the context is checked for a compaction, so a
/// stop while they start leaves the conversation as it was.
fn delete_edited(
    v: &mut Vault,
    conversation_id: &str,
    entry_id: &str,
    summary_before: Option<&str>,
) -> AppResult<()> {
    v.ai_delete_entries_from(conversation_id, entry_id)?;
    let mut conversation = find_conversation(v, conversation_id)?;
    if conversation
        .context_start
        .as_deref()
        .is_some_and(|start| start >= entry_id)
    {
        conversation.context_start = summary_before.map(str::to_owned);
        v.put(Some(conversation_id), Item::AiConversation(conversation))?;
    }
    Ok(())
}
