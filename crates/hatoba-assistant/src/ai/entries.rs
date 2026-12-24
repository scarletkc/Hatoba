use std::collections::HashMap;
use std::sync::Arc;

use hatoba_ai::entry::{AiEntry, EntryBody, ToolStatus, fix_up_missing_results};
use hatoba_ai::tools::blocks::leading_blocks;
use hatoba_core::model::{AiConversation, Item};
use hatoba_core::{AiEntriesStamp, Vault};
use zeroize::Zeroizing;

use super::view::entry_view;
use crate::dto::AiEntryView;
use crate::error::{AppError, AppResult};
use crate::now_ms;

pub(super) struct Entries {
    pub(super) ids: Vec<String>,
    pub(super) list: Vec<Arc<AiEntry>>,
}

impl Entries {
    pub(super) fn load(v: &Vault, conversation_id: &str) -> AppResult<Self> {
        Ok(Self::decode(
            conversation_id,
            v.ai_entries(conversation_id)?,
        ))
    }

    pub(super) fn load_from(v: &Vault, conversation_id: &str, entry_id: &str) -> AppResult<Self> {
        Ok(Self::decode(
            conversation_id,
            v.ai_entries_from(conversation_id, entry_id)?,
        ))
    }

    pub(super) fn load_after(v: &Vault, conversation_id: &str, entry_id: &str) -> AppResult<Self> {
        Ok(Self::decode(
            conversation_id,
            v.ai_entries_after(conversation_id, entry_id)?,
        ))
    }

    /// The checks of an open call read only the conversation's newest response and what follows
    /// it. Falls back to a full load when `response` was deleted since it was recorded.
    pub(super) fn load_open(
        v: &Vault,
        conversation_id: &str,
        response: Option<&str>,
    ) -> AppResult<Self> {
        if let Some(id) = response {
            let entries = Self::load_from(v, conversation_id, id)?;
            if entries
                .list
                .iter()
                .any(|e| matches!(e.body, EntryBody::Assistant(_)))
            {
                return Ok(entries);
            }
        }
        Self::load(v, conversation_id)
    }

    pub(super) fn empty() -> Self {
        Self {
            ids: Vec::new(),
            list: Vec::new(),
        }
    }

    pub(super) fn push(&mut self, entry_id: String, entry: AiEntry) {
        self.push_shared(entry_id, Arc::new(entry));
    }

    pub(super) fn push_shared(&mut self, entry_id: String, entry: Arc<AiEntry>) {
        self.ids.push(entry_id);
        self.list.push(entry);
    }

    pub(super) fn extend(&mut self, other: Self) {
        self.ids.extend(other.ids);
        self.list.extend(other.list);
    }

    pub(super) fn truncate_from(&mut self, entry_id: &str) {
        let keep = self.ids.partition_point(|id| id.as_str() < entry_id);
        self.ids.truncate(keep);
        self.list.truncate(keep);
    }

    pub(super) fn entry_index(&self, entry_id: &str) -> Option<usize> {
        self.ids
            .binary_search_by(|id| id.as_str().cmp(entry_id))
            .ok()
    }

    pub(super) fn newest_response(&self) -> Option<String> {
        let at = self
            .list
            .iter()
            .rposition(|e| matches!(e.body, EntryBody::Assistant(_)))?;
        Some(self.ids[at].clone())
    }

    /// The reply the conversation ends with, when a failure or a stop cut it off. What follows it
    /// are the cancelled results of its calls, none of which ran.
    pub(super) fn cut_off_reply(&self) -> Option<String> {
        let at = self
            .list
            .iter()
            .rposition(|e| !matches!(e.body, EntryBody::Tool { .. }))?;
        matches!(&self.list[at].body, EntryBody::Assistant(a) if a.interrupted)
            .then(|| self.ids[at].clone())
    }

    fn decode(conversation_id: &str, stored: Vec<hatoba_core::StoredEntry>) -> Self {
        let mut entries = Self {
            ids: Vec::with_capacity(stored.len()),
            list: Vec::with_capacity(stored.len()),
        };
        for hatoba_core::StoredEntry { entry_id, json } in stored {
            match serde_json::from_str::<AiEntry>(&json) {
                Ok(entry) => {
                    entries.ids.push(entry_id);
                    entries.list.push(Arc::new(entry));
                }
                Err(_) => tracing::warn!(
                    conversation_id,
                    entry_id = %entry_id,
                    "unreadable conversation entry skipped"
                ),
            }
        }
        entries
    }

    pub(super) fn context_from(&self, context_start: Option<&str>) -> usize {
        context_start.map_or(0, |start| {
            self.ids.partition_point(|id| id.as_str() < start)
        })
    }

    pub(super) fn views(&self) -> Vec<AiEntryView> {
        self.ids
            .iter()
            .zip(&self.list)
            .map(|(id, entry)| entry_view(id, entry))
            .collect()
    }

    pub(super) fn newest_results(&self, call_ids: &[String]) -> Vec<AiEntryView> {
        let after = self
            .list
            .iter()
            .rposition(|e| matches!(e.body, EntryBody::Assistant(_)))
            .map_or(0, |i| i + 1);
        self.ids[after..]
            .iter()
            .zip(&self.list[after..])
            .filter(|(_, e)| {
                matches!(&e.body, EntryBody::Tool { tool_call_id, .. } if call_ids.contains(tool_call_id))
            })
            .map(|(id, entry)| entry_view(id, entry))
            .collect()
    }
}

pub(super) struct CachedEntries {
    pub(super) entries: Entries,
    pub(super) stamp: AiEntriesStamp,
}

impl CachedEntries {
    pub(super) fn load(v: &Vault, conversation_id: &str) -> AppResult<Self> {
        let entries = Entries::load(v, conversation_id)?;
        let stamp = v.ai_entries_stamp();
        Ok(Self { entries, stamp })
    }

    pub(super) fn from_parts(entries: Entries, stamp: AiEntriesStamp) -> Self {
        Self { entries, stamp }
    }

    /// Reuses cached entries when no message part changed, reads only the entries after the last
    /// one it holds when every change was an append, and reloads whole otherwise.
    pub(super) fn sync(&mut self, v: &Vault, conversation_id: &str) -> AppResult<()> {
        let now = v.ai_entries_stamp();
        if now == self.stamp {
            return Ok(());
        }
        // Past the last entry held rather than the newest header: an entry that was incomplete
        // or unreadable when the cache was loaded is read again.
        if now.rewrite_version == self.stamp.rewrite_version
            && let Some(cursor) = self.entries.ids.last()
        {
            let added = Entries::load_after(v, conversation_id, cursor)?;
            self.entries.extend(added);
            self.stamp = now;
            return Ok(());
        }
        self.entries = Entries::load(v, conversation_id)?;
        self.stamp = now;
        Ok(())
    }

    pub(super) fn push(&mut self, entry_id: String, entry: AiEntry, stamp: AiEntriesStamp) {
        self.push_shared(entry_id, Arc::new(entry), stamp);
    }

    pub(super) fn push_shared(
        &mut self,
        entry_id: String,
        entry: Arc<AiEntry>,
        stamp: AiEntriesStamp,
    ) {
        self.entries.push_shared(entry_id, entry);
        self.stamp = stamp;
    }

    pub(super) fn truncate_from(&mut self, entry_id: &str, stamp: AiEntriesStamp) {
        self.entries.truncate_from(entry_id);
        self.stamp = stamp;
    }
}

/// `known`: the results of calls that ran when the turn stopped: what a tool that had ended
/// returned, or a cancelled result that says what the call may have done (a write that may
/// have changed the file, a command that may still run).
pub(super) fn cancel_open_calls(
    v: &mut Vault,
    conversation_id: &str,
    entries: &mut Entries,
    mut known: HashMap<String, (ToolStatus, String)>,
) -> AppResult<Vec<AiEntryView>> {
    let now = now_ms();
    let mut views = Vec::new();
    for call_id in fix_up_missing_results(&entries.list) {
        let entry = match known.remove(&call_id) {
            Some((status, content)) => AiEntry::tool(now, call_id, status, content),
            None => AiEntry::cancelled_result(now, call_id),
        };
        let entry_id = append(v, conversation_id, &entry)?;
        views.push(entry_view(&entry_id, &entry));
        entries.push(entry_id, entry);
    }
    Ok(views)
}

pub(super) fn append(v: &mut Vault, conversation_id: &str, entry: &AiEntry) -> AppResult<String> {
    let json = Zeroizing::new(
        serde_json::to_string(entry)
            .map_err(|_| AppError::internal("could not encode a conversation entry"))?,
    );
    Ok(v.ai_append_entry(conversation_id, &json)?)
}

pub fn find_conversation(v: &Vault, id: &str) -> AppResult<AiConversation> {
    v.get(id)
        .and_then(Item::as_ai_conversation)
        .cloned()
        .ok_or_else(|| AppError::not_found("conversation"))
}

/// The blocks the message starts with are skipped, so the title is the first non-empty line
/// the user typed, or the first attachment's name when nothing was typed (the panel sends
/// nothing without typed text, so that is only a fallback). Hatoba's notes never title it.
pub(super) fn title_of(text: &str) -> String {
    let (blocks, typed) = leading_blocks(text);
    let line = typed
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            blocks
                .iter()
                .find(|b| !b.kind.note)
                .map(|b| (b.kind.title)(&b.attrs))
        })
        .unwrap_or_default();
    line.chars().take(60).collect()
}
