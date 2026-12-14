//! A conversation is an `ai_conversation` item plus its entries, which are stored as `ai_message`
//! items:
//!
//! * An entry is written once and never changes, so entries never conflict: two devices that
//!   append to one conversation merge on sync, ordered by `entry_id` (a UUIDv7 that
//!   [`Vault::ai_append_entry`] makes greater than every id already in the conversation).
//! * An entry's JSON is split across as many parts as it takes to keep each part's item plaintext
//!   within [`AI_PART_MAX_BYTES`], so every envelope stays under the Worker's 64 KB limit (§6.2).
//! * The item map keeps the header of a part and not its `data`. [`Vault::ai_entries`] reads a
//!   conversation back from the local database and decrypts it again; [`Vault::ai_entries_from`]
//!   reads only its newest entries, picked by their headers.
//! * Deleting a conversation or a skill tombstones everything that belongs to it (§6.5), and
//!   editing a message to send it again tombstones that entry and every later one. Parts that
//!   another device added to a conversation deleted here (or the other way round) are tombstoned
//!   after each sync pull and unlock ([`Vault::ai_sweep_orphaned_parts`]).

use std::collections::{BTreeMap, HashMap};
use std::ops::Bound;

use uuid::{Builder, Uuid};
use zeroize::{Zeroize, Zeroizing};

use crate::crypto::{Aad, VaultCipher, random_bytes, seal};
use crate::error::{Error, Result};
use crate::model::{
    AiConversation, AiMemory, AiMessage, AiProvider, Item, McpServer, SearchProvider, Skill,
    SkillFile, new_id,
};
use crate::store::{ItemRow, StoreOps};
use crate::vault::{Vault, decode_envelope_with_cipher, next_updated_at};

/// The whole item JSON, with the escaped `data`. The envelope adds 16 bytes of tag and base64,
/// about 55 KB in all.
pub const AI_PART_MAX_BYTES: usize = 40 * 1024;

/// Changes to the AI message parts of the whole vault since unlock. While `rewrite_version` stays,
/// every change was a new entry newer than all the others, so entries read before are still
/// current and [`Vault::ai_entries_after`] brings what was added.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AiEntriesStamp {
    pub version: u64,
    pub rewrite_version: u64,
}

/// The JSON is conversation content and is wiped when dropped.
#[derive(Clone, PartialEq, Eq)]
pub struct StoredEntry {
    pub entry_id: String,
    pub json: Zeroizing<String>,
}

impl std::fmt::Debug for StoredEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredEntry")
            .field("entry_id", &self.entry_id)
            .field(
                "json",
                &format_args!("<{} bytes redacted>", self.json.len()),
            )
            .finish()
    }
}

impl Vault {
    #[must_use]
    pub fn ai_providers(&self) -> Vec<(String, AiProvider)> {
        self.collect(Item::as_ai_provider)
    }

    #[must_use]
    pub fn search_providers(&self) -> Vec<(String, SearchProvider)> {
        self.collect(Item::as_search_provider)
    }

    #[must_use]
    pub fn ai_conversations(&self) -> Vec<(String, AiConversation)> {
        self.collect(Item::as_ai_conversation)
    }

    #[must_use]
    pub fn skills(&self) -> Vec<(String, Skill)> {
        self.collect(Item::as_skill)
    }

    #[must_use]
    pub fn skill_files(&self, skill_id: &str) -> Vec<(String, SkillFile)> {
        self.items()
            .filter_map(|(id, item)| {
                item.as_skill_file()
                    .filter(|f| f.skill_id == skill_id)
                    .map(|f| (id.to_owned(), f.clone()))
            })
            .collect()
    }

    #[must_use]
    pub fn mcp_servers(&self) -> Vec<(String, McpServer)> {
        self.collect(Item::as_mcp_server)
    }

    /// Oldest first: their ids are UUIDv7s.
    #[must_use]
    pub fn ai_memories(&self) -> Vec<(String, AiMemory)> {
        self.collect(Item::as_ai_memory)
    }

    fn message_headers<'a>(
        &'a self,
        conversation_id: &'a str,
    ) -> impl Iterator<Item = (&'a str, &'a AiMessage)> + 'a {
        self.items().filter_map(move |(id, item)| {
            item.as_ai_message()
                .filter(|m| m.conversation_id == conversation_id)
                .map(|m| (id, m))
        })
    }

    /// The parts are read from the local database and decrypted again, because the item map holds
    /// no message data. An entry whose parts have not all arrived yet (sync delivers items in any
    /// order) or whose parts cannot be decrypted is left out; the log carries the item id only.
    pub fn ai_entries(&self, conversation_id: &str) -> Result<Vec<StoredEntry>> {
        self.read_entries(conversation_id, Bound::Unbounded)
    }

    /// Leaves out the same incomplete and unreadable entries as [`ai_entries`](Self::ai_entries).
    /// The headers pick the entries, so earlier ones are neither read nor decrypted.
    pub fn ai_entries_from(
        &self,
        conversation_id: &str,
        entry_id: &str,
    ) -> Result<Vec<StoredEntry>> {
        self.read_entries(conversation_id, Bound::Included(entry_id))
    }

    /// Like [`ai_entries_from`](Self::ai_entries_from), without the entry `entry_id` itself.
    pub fn ai_entries_after(
        &self,
        conversation_id: &str,
        entry_id: &str,
    ) -> Result<Vec<StoredEntry>> {
        self.read_entries(conversation_id, Bound::Excluded(entry_id))
    }

    /// The ids of the entries [`ai_entries_from`](Self::ai_entries_from) would return if every
    /// part could be decrypted, from the headers alone.
    pub fn ai_entry_ids_from(
        &self,
        conversation_id: &str,
        from: Option<&str>,
    ) -> Result<Vec<String>> {
        if !self.is_unlocked() {
            return Err(Error::Locked);
        }
        let from = from.map_or(Bound::Unbounded, Bound::Included);
        Ok(self
            .entry_plan(conversation_id, from)
            .into_iter()
            .map(|(entry_id, _, _)| entry_id.to_owned())
            .collect())
    }

    #[must_use]
    pub fn ai_entries_stamp(&self) -> AiEntriesStamp {
        self.unlocked
            .as_ref()
            .map(|u| u.items.ai_stamp())
            .unwrap_or_default()
    }

    #[cfg(any(test, feature = "test-util"))]
    #[must_use]
    pub fn ai_parts_read(&self) -> usize {
        self.ai_parts_read
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    fn entry_plan<'a>(&'a self, conversation_id: &'a str, from: Bound<&str>) -> Vec<EntryPlan<'a>> {
        // `parts` maps a part number to the item holding it (the first by item id if two items
        // claim the same part).
        struct Pending<'a> {
            part_count: u32,
            consistent: bool,
            parts: BTreeMap<u32, &'a str>,
        }
        let mut pending: BTreeMap<&str, Pending<'_>> = BTreeMap::new();
        for (item_id, header) in self.message_headers(conversation_id) {
            let id = header.entry_id.as_str();
            let wanted = match from {
                Bound::Included(from) => id >= from,
                Bound::Excluded(from) => id > from,
                Bound::Unbounded => true,
            };
            if !wanted {
                continue;
            }
            let entry = pending
                .entry(header.entry_id.as_str())
                .or_insert_with(|| Pending {
                    part_count: header.part_count,
                    consistent: true,
                    parts: BTreeMap::new(),
                });
            entry.consistent &= entry.part_count == header.part_count;
            entry.parts.entry(header.part).or_insert(item_id);
        }

        let mut complete_entries: Vec<EntryPlan<'_>> = Vec::with_capacity(pending.len());
        for (entry_id, entry) in pending {
            let complete = entry.consistent
                && entry.part_count > 0
                && usize::try_from(entry.part_count).is_ok_and(|n| n == entry.parts.len())
                && entry.parts.keys().next_back() == Some(&(entry.part_count - 1));
            if !complete {
                tracing::debug!(
                    conversation_id,
                    entry_id,
                    "conversation entry is incomplete; skipping"
                );
                continue;
            }
            complete_entries.push((
                entry_id,
                entry.part_count,
                entry.parts.into_iter().collect(),
            ));
        }
        complete_entries
    }

    fn read_entries(&self, conversation_id: &str, from: Bound<&str>) -> Result<Vec<StoredEntry>> {
        let unlocked = self.unlocked.as_ref().ok_or(Error::Locked)?;
        let complete_entries = self.entry_plan(conversation_id, from);
        if complete_entries.is_empty() {
            return Ok(Vec::new());
        }
        let part_ids: Vec<&str> = complete_entries
            .iter()
            .flat_map(|(_, _, parts)| parts.iter().map(|&(_, item_id)| item_id))
            .collect();

        let envelopes = self.store.live_envelopes_by_ids(&part_ids)?;
        let cipher = VaultCipher::new(&unlocked.vault_key);
        #[cfg(any(test, feature = "test-util"))]
        let parts_read = &self.ai_parts_read;

        let decode_entry = |entry_id: &str,
                            part_count: u32,
                            parts: &[(u32, &str)],
                            scratch: &mut Zeroizing<Vec<u8>>|
         -> Option<StoredEntry> {
            let mut pieces: Vec<Zeroizing<String>> = Vec::with_capacity(parts.len());
            for &(part, item_id) in parts {
                #[cfg(any(test, feature = "test-util"))]
                parts_read.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let readable = envelopes.get(item_id).and_then(|env| {
                    decode_envelope_with_cipher(&cipher, item_id, env, scratch).ok()
                });
                match readable {
                    Some(Item::AiMessage(mut m))
                        if m.conversation_id == conversation_id
                            && m.entry_id == entry_id
                            && m.part == part
                            && m.part_count == part_count =>
                    {
                        pieces.push(Zeroizing::new(std::mem::take(&mut m.data)));
                    }
                    other => {
                        // `pieces` wipes itself.
                        if let Some(mut item) = other {
                            item.zeroize();
                        }
                        tracing::warn!(
                            item_id,
                            "conversation entry part could not be read; skipping entry"
                        );
                        return None;
                    }
                }
            }
            // One allocation of the final size, so no un-wiped copy is left behind.
            let json = if pieces.len() == 1 {
                pieces.pop().expect("len == 1")
            } else {
                let mut json =
                    Zeroizing::new(String::with_capacity(pieces.iter().map(|p| p.len()).sum()));
                for piece in &pieces {
                    json.push_str(piece);
                }
                json
            };
            Some(StoredEntry {
                entry_id: entry_id.to_owned(),
                json,
            })
        };

        let threads = std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(1);
        const PARALLEL_THRESHOLD: usize = 64;
        if threads <= 1 || part_ids.len() < PARALLEL_THRESHOLD || complete_entries.len() < 4 {
            let mut out = Vec::with_capacity(complete_entries.len());
            let mut scratch = Zeroizing::new(Vec::new());
            for (entry_id, part_count, parts) in &complete_entries {
                if let Some(entry) = decode_entry(entry_id, *part_count, parts, &mut scratch) {
                    out.push(entry);
                }
            }
            return Ok(out);
        }

        let workers = threads.min(complete_entries.len() / 2).max(1);
        let chunk_size = complete_entries.len().div_ceil(workers);
        let decoded_chunks: Vec<Vec<StoredEntry>> = std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(workers);
            for chunk in complete_entries.chunks(chunk_size) {
                let decode_entry = &decode_entry;
                handles.push(scope.spawn(move || {
                    let mut local = Vec::with_capacity(chunk.len());
                    let mut scratch = Zeroizing::new(Vec::new());
                    for (entry_id, part_count, parts) in chunk {
                        if let Some(entry) =
                            decode_entry(entry_id, *part_count, parts, &mut scratch)
                        {
                            local.push(entry);
                        }
                    }
                    local
                }));
            }
            handles
                .into_iter()
                .map(|h| h.join().expect("ai entry decode worker panicked"))
                .collect()
        });

        let mut out = Vec::with_capacity(complete_entries.len());
        for chunk in decoded_chunks {
            out.extend(chunk);
        }
        Ok(out)
    }

    /// The id is a fresh UUIDv7 greater than every entry id already in the conversation, even when
    /// this device's clock is behind the device that wrote the last one. All parts are stored in
    /// one transaction, dirty, so they sync together. The conversation item itself is not touched;
    /// see [`ai_last_activity`](Self::ai_last_activity).
    pub fn ai_append_entry(&mut self, conversation_id: &str, json: &str) -> Result<String> {
        if !self.is_unlocked() {
            return Err(Error::Locked);
        }
        if !matches!(self.get(conversation_id), Some(Item::AiConversation(_))) {
            return Err(Error::ItemNotFound(conversation_id.to_owned()));
        }
        let now = self.clock.now_ms();
        let last = self
            .message_headers(conversation_id)
            .map(|(_, m)| m.entry_id.as_str())
            .max();
        let entry_id = next_entry_id(now, last)?;

        let Self {
            store, unlocked, ..
        } = self;
        let unlocked = unlocked.as_mut().ok_or(Error::Locked)?;
        let parts = seal_entry(&unlocked.vault_key, conversation_id, &entry_id, json, now)?;
        store.transaction(|tx| {
            for (row, _) in &parts {
                tx.upsert_item_row(row)?;
            }
            Ok(())
        })?;
        unlocked.items.insert_entry(
            &entry_id,
            parts.into_iter().map(|(row, header)| (row.id, header)),
        );
        Ok(entry_id)
    }

    /// The conversation item and every part are stored in one transaction, dirty, so a fork is
    /// never left half written and syncs whole.
    ///
    /// Each entry gets a fresh UUIDv7, each greater than the one before, as
    /// [`ai_append_entry`](Self::ai_append_entry) would give them one after another. The JSON is
    /// stored as it is. `context_start` is the index of the entry whose new id becomes the
    /// conversation's `context_start`, which is `None` without one.
    pub fn ai_create_conversation(
        &mut self,
        mut conversation: AiConversation,
        entries: &[&str],
        context_start: Option<usize>,
    ) -> Result<(String, Vec<String>)> {
        if !self.is_unlocked() {
            return Err(Error::Locked);
        }
        let now = self.clock.now_ms();
        let id = new_id();

        let Self {
            store, unlocked, ..
        } = self;
        let unlocked = unlocked.as_mut().ok_or(Error::Locked)?;
        let key = &unlocked.vault_key;
        let mut entry_ids: Vec<String> = Vec::with_capacity(entries.len());
        let mut parts = Vec::with_capacity(entries.len());
        for json in entries {
            let entry_id = next_entry_id(now, entry_ids.last().map(String::as_str))?;
            parts.push(seal_entry(key, &id, &entry_id, json, now)?);
            entry_ids.push(entry_id);
        }
        conversation.context_start = context_start.and_then(|i| entry_ids.get(i)).cloned();
        conversation.updated_at = now;
        let item = Item::AiConversation(conversation);
        let envelope = seal(key, &Aad::item(&id), &item.to_plaintext()?)?;
        store.transaction(|tx| {
            tx.upsert_item_row(&ItemRow::live(id.clone(), envelope.to_json(), 0, now))?;
            for (row, _) in parts.iter().flatten() {
                tx.upsert_item_row(row)?;
            }
            Ok(())
        })?;
        unlocked.items.insert(id.clone(), item);
        for (entry_id, parts) in entry_ids.iter().zip(parts) {
            unlocked.items.insert_entry(
                entry_id,
                parts.into_iter().map(|(row, header)| (row.id, header)),
            );
        }
        Ok((id, entry_ids))
    }

    /// From memory, with no decryption.
    #[must_use]
    pub fn ai_last_activity(&self, conversation_id: &str) -> i64 {
        let conversation = match self.get(conversation_id) {
            Some(Item::AiConversation(c)) => c.updated_at,
            _ => 0,
        };
        self.message_headers(conversation_id)
            .map(|(_, m)| m.updated_at)
            .fold(conversation, i64::max)
    }

    /// One pass over the item map (a list would otherwise pass over every item per conversation).
    #[must_use]
    pub fn ai_last_activities(&self) -> HashMap<String, i64> {
        let mut last: HashMap<String, i64> = HashMap::new();
        for (id, item) in self.items() {
            let (conversation_id, at) = match item {
                Item::AiConversation(c) => (id, c.updated_at),
                Item::AiMessage(m) => (m.conversation_id.as_str(), m.updated_at),
                _ => continue,
            };
            last.entry(conversation_id.to_owned())
                .and_modify(|t| *t = (*t).max(at))
                .or_insert(at);
        }
        last
    }

    /// As when another device deleted a conversation while this one added entries offline: the
    /// tombstone arrived first, or the parts were written after it. Then sweeps the file snapshots
    /// ([`ai_sweep_file_snapshots`](Self::ai_sweep_file_snapshots)).
    ///
    /// Parts of a conversation this device has no row for at all are kept: a sync pull may bring
    /// parts before their conversation (pages come in any order).
    pub fn ai_sweep_orphaned_parts(&mut self) -> Result<usize> {
        if !self.is_unlocked() {
            return Err(Error::Locked);
        }
        let mut deleted: HashMap<&str, bool> = HashMap::new();
        let mut orphans = Vec::new();
        for (id, item) in self.items() {
            let Some(m) = item.as_ai_message() else {
                continue;
            };
            let conversation = m.conversation_id.as_str();
            let gone = match deleted.get(conversation) {
                Some(gone) => *gone,
                None => {
                    let gone = self.get(conversation).is_none()
                        && self
                            .store
                            .item_row(conversation)?
                            .is_some_and(|row| row.deleted);
                    deleted.insert(conversation, gone);
                    gone
                }
            };
            if gone {
                orphans.push(id.to_owned());
            }
        }
        if !orphans.is_empty() {
            self.tombstone(&orphans)?;
        }
        // Device-local, so nothing to sync: the file snapshots of conversations and responses that
        // are gone.
        match self.ai_sweep_file_snapshots() {
            Ok(0) => {}
            Ok(snapshots) => tracing::info!(snapshots, "deleted file snapshots of deleted entries"),
            Err(e) => tracing::warn!("could not delete orphaned file snapshots: {e}"),
        }
        Ok(orphans.len())
    }

    /// Parts without a conversation item (it was deleted on another device while this one added
    /// entries) are deleted too.
    pub fn ai_delete_conversation(&mut self, conversation_id: &str) -> Result<()> {
        if !self.is_unlocked() {
            return Err(Error::Locked);
        }
        let mut ids: Vec<String> = match self.get(conversation_id) {
            Some(Item::AiConversation(_)) => vec![conversation_id.to_owned()],
            Some(_) => return Err(Error::InvalidItem("not a conversation".into())),
            None => Vec::new(),
        };
        ids.extend(
            self.message_headers(conversation_id)
                .map(|(id, _)| id.to_owned()),
        );
        if ids.is_empty() {
            return Err(Error::ItemNotFound(conversation_id.to_owned()));
        }
        self.tombstone(&ids)?;
        // The device-local snapshots of its file changes. The deletion is committed by now, so a
        // failure here is logged; the sweep after unlock deletes them later.
        if let Err(e) = self.store.delete_snapshots(conversation_id, None) {
            tracing::warn!("could not delete the conversation's file snapshots: {e}");
        }
        Ok(())
    }

    /// Entries are ordered by `entry_id`, so "later" means a greater id, wherever it was written.
    /// The conversation item is not touched; a `context_start` that pointed at a deleted entry is
    /// the caller's to move.
    pub fn ai_delete_entries_from(
        &mut self,
        conversation_id: &str,
        entry_id: &str,
    ) -> Result<usize> {
        if !self.is_unlocked() {
            return Err(Error::Locked);
        }
        if !matches!(self.get(conversation_id), Some(Item::AiConversation(_))) {
            return Err(Error::ItemNotFound(conversation_id.to_owned()));
        }
        let mut entries = std::collections::BTreeSet::new();
        let mut ids = Vec::new();
        let mut found = false;
        for (id, header) in self.message_headers(conversation_id) {
            if header.entry_id.as_str() >= entry_id {
                found |= header.entry_id == entry_id;
                entries.insert(header.entry_id.clone());
                ids.push(id.to_owned());
            }
        }
        if !found {
            return Err(Error::ItemNotFound(entry_id.to_owned()));
        }
        self.tombstone(&ids)?;
        if let Err(e) = self.store.delete_snapshots(conversation_id, Some(entry_id)) {
            tracing::warn!("could not delete the deleted entries' file snapshots: {e}");
        }
        Ok(entries.len())
    }

    pub fn skill_delete(&mut self, skill_id: &str) -> Result<()> {
        if !self.is_unlocked() {
            return Err(Error::Locked);
        }
        match self.get(skill_id) {
            Some(Item::Skill(_)) => {}
            Some(_) => return Err(Error::InvalidItem("not a skill".into())),
            None => return Err(Error::ItemNotFound(skill_id.to_owned())),
        }
        let mut ids = vec![skill_id.to_owned()];
        ids.extend(self.skill_files(skill_id).into_iter().map(|(id, _)| id));
        self.tombstone(&ids)
    }

    pub fn ai_memories_delete_all(&mut self) -> Result<usize> {
        if !self.is_unlocked() {
            return Err(Error::Locked);
        }
        let ids: Vec<String> = self.ai_memories().into_iter().map(|(id, _)| id).collect();
        self.tombstone(&ids)?;
        Ok(ids.len())
    }

    fn tombstone(&mut self, ids: &[String]) -> Result<()> {
        let now = self.clock.now_ms();
        let Self {
            store, unlocked, ..
        } = self;
        let unlocked = unlocked.as_mut().ok_or(Error::Locked)?;
        store.transaction(|tx| {
            for id in ids {
                let Some(row) = tx.item_row(id)?.filter(|r| !r.deleted) else {
                    continue;
                };
                tx.upsert_item_row(&ItemRow::tombstone(
                    id.clone(),
                    row.revision,
                    next_updated_at(Some(&row), now),
                ))?;
            }
            Ok(())
        })?;
        for id in ids {
            if let Some(mut item) = unlocked.items.remove(id) {
                item.zeroize();
            }
        }
        Ok(())
    }
}

type EntryPlan<'a> = (&'a str, u32, Vec<(u32, &'a str)>);

/// The random bits of a fresh id may fall below the previous id of the same millisecond (or the
/// previous id may come from a device whose clock is ahead), so the id is then derived from `after`
/// instead.
fn next_entry_id(now_ms: i64, after: Option<&str>) -> Result<String> {
    let millis = u64::try_from(now_ms).unwrap_or(0);
    let fresh = Builder::from_unix_timestamp_millis(millis, &random_bytes::<10>()?).into_uuid();
    let id = match after.and_then(|s| Uuid::parse_str(s).ok()) {
        Some(prev) if prev >= fresh => successor(prev),
        _ => fresh,
    };
    Ok(id.to_string())
}

/// The next UUIDv7 after `prev`: the 74 bits after the timestamp count up, carrying into the
/// timestamp (the version and variant bits stay put). Anything that is not a UUIDv7 of this
/// shape gets the plain numeric successor, which is still greater.
fn successor(prev: Uuid) -> Uuid {
    const RAND_B_BITS: u32 = 62;
    const COUNTER_BITS: u32 = 74;
    let v = prev.as_u128();
    let mut millis = v >> 80;
    let rand_a = (v >> 64) & 0xfff;
    let rand_b = v & ((1 << RAND_B_BITS) - 1);
    let mut counter = ((rand_a << RAND_B_BITS) | rand_b) + 1;
    if counter >> COUNTER_BITS != 0 {
        counter = 0;
        millis += 1;
    }
    let next = Uuid::from_u128(
        (millis << 80)
            | (0x7 << 76)
            | ((counter >> RAND_B_BITS) << 64)
            | (0b10 << 62)
            | (counter & ((1 << RAND_B_BITS) - 1)),
    );
    if next > prev {
        next
    } else {
        Uuid::from_u128(prev.as_u128().saturating_add(1))
    }
}

fn seal_entry(
    key: &[u8; 32],
    conversation_id: &str,
    entry_id: &str,
    json: &str,
    now: i64,
) -> Result<Vec<(ItemRow, Item)>> {
    let slices = split_entry(conversation_id, entry_id, json)?;
    let part_count = u32::try_from(slices.len())
        .map_err(|_| Error::InvalidItem("the entry is too large".into()))?;
    let mut parts = Vec::with_capacity(slices.len());
    for (part, slice) in (0..part_count).zip(&slices) {
        let id = new_id();
        let mut item = Item::AiMessage(AiMessage {
            conversation_id: conversation_id.to_owned(),
            entry_id: entry_id.to_owned(),
            part,
            part_count,
            data: (*slice).to_owned(),
            updated_at: now,
        });
        let plain = item.to_plaintext()?;
        if plain.len() > AI_PART_MAX_BYTES {
            return Err(Error::InvalidItem(
                "an entry part exceeds the size limit".into(),
            ));
        }
        let envelope = seal(key, &Aad::item(&id), &plain)?;
        item.strip_message_data();
        parts.push((ItemRow::live(id, envelope.to_json(), 0, now), item));
    }
    Ok(parts)
}

fn escaped_len(c: char) -> usize {
    match c {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        c if c < ' ' => 6,
        c => c.len_utf8(),
    }
}

fn split_entry<'a>(conversation_id: &str, entry_id: &str, json: &'a str) -> Result<Vec<&'a str>> {
    // The item without data, with the widest numbers it can carry.
    let template = Item::AiMessage(AiMessage {
        conversation_id: conversation_id.to_owned(),
        entry_id: entry_id.to_owned(),
        part: u32::MAX,
        part_count: u32::MAX,
        data: String::new(),
        updated_at: i64::MIN,
    });
    // `data` is written between quotes, and those are part of the template already.
    let budget = AI_PART_MAX_BYTES.saturating_sub(template.to_plaintext()?.len());
    if budget < 8 {
        return Err(Error::InvalidItem("malformed conversation id".into()));
    }
    let mut slices = Vec::new();
    let (mut start, mut used) = (0, 0);
    for (at, c) in json.char_indices() {
        let width = escaped_len(c);
        if used + width > budget {
            slices.push(&json[start..at]);
            start = at;
            used = 0;
        }
        used += width;
    }
    slices.push(&json[start..]);
    Ok(slices)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::crypto::open_json;
    use crate::model::{AiAuthHeader, AiModel, AiProtocol, McpTransport, SETTINGS_ID, SearchKind};
    use crate::test_support::{TEST_PASSWORD as PW, unlocked_vault as vault};
    use crate::vault::Clock;

    fn conversation(vault: &mut Vault, title: &str) -> String {
        vault
            .put(
                None,
                Item::AiConversation(AiConversation {
                    title: title.into(),
                    ..AiConversation::default()
                }),
            )
            .unwrap()
    }

    fn cached_messages(vault: &Vault) -> Vec<AiMessage> {
        vault
            .items()
            .filter_map(|(_, i)| i.as_ai_message().cloned())
            .collect()
    }

    fn nasty(chars: usize) -> String {
        const ALPHABET: [char; 12] = [
            '"', '\\', '\n', '\t', '\u{1}', 'a', '7', '日', '本', 'é', '😀', ' ',
        ];
        (0..chars)
            .map(|i| ALPHABET[(i * 7 + i / 5) % ALPHABET.len()])
            .collect()
    }

    #[test]
    fn escaped_len_matches_serde_json() {
        let mut chars: Vec<char> = (0u32..0x80).filter_map(char::from_u32).collect();
        chars.extend([
            'é',
            '日',
            '😀',
            '\u{7f}',
            '\u{ff}',
            '\u{2028}',
            '\u{10ffff}',
        ]);
        for c in chars {
            let encoded = serde_json::to_string(&c.to_string()).unwrap();
            assert_eq!(escaped_len(c), encoded.len() - 2, "char {:?}", c);
        }
    }

    #[test]
    fn small_entries_are_one_part() {
        let (mut vault, _clock) = vault();
        let conv = conversation(&mut vault, "t");
        let json = r#"{"created_at":1,"role":"user","text":"hi"}"#;
        let id = vault.ai_append_entry(&conv, json).unwrap();
        let entries = vault.ai_entries(&conv).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].entry_id, id);
        assert_eq!(entries[0].json.as_str(), json);
        let headers = cached_messages(&vault);
        assert_eq!((headers[0].part, headers[0].part_count), (0, 1));
        let empty = vault.ai_append_entry(&conv, "").unwrap();
        assert_eq!(
            vault.ai_entries(&conv).unwrap().last().unwrap().entry_id,
            empty
        );
        assert!(
            vault
                .ai_entries(&conv)
                .unwrap()
                .last()
                .unwrap()
                .json
                .is_empty()
        );
    }

    #[test]
    fn a_large_entry_splits_within_the_limits_and_reassembles() {
        let (mut vault, _clock) = vault();
        let conv = conversation(&mut vault, "big");
        // About 300 KB of text; much of it escapes to two or six bytes, the rest is multi-byte.
        let body = nasty(110_000);
        let json = serde_json::to_string(&json!({"role":"tool","content":body})).unwrap();
        assert!(json.len() > 300 * 1024, "{} bytes", json.len());
        let id = vault.ai_append_entry(&conv, &json).unwrap();

        let mut parts = 0;
        for row in vault.store.item_rows().unwrap() {
            if row.id == SETTINGS_ID || row.id == conv {
                continue;
            }
            let env = row.envelope.as_deref().unwrap();
            let plain = open_json(
                &vault.unlocked.as_ref().unwrap().vault_key,
                &Aad::item(&row.id),
                env,
            )
            .unwrap();
            let part = Item::from_plaintext(&plain).unwrap();
            let part = part.as_ai_message().unwrap();
            parts += 1;
            assert!(
                plain.len() <= AI_PART_MAX_BYTES,
                "{} byte plaintext",
                plain.len()
            );
            if part.part + 1 < part.part_count {
                assert!(plain.len() > AI_PART_MAX_BYTES - 64, "parts are filled up");
            }
            assert!(env.len() < 56 * 1024, "{} byte envelope", env.len());
        }
        assert!(parts >= 8, "{parts} parts");
        let headers = cached_messages(&vault);
        assert_eq!(headers.len(), parts);
        assert!(headers.iter().all(|h| h.entry_id == id
            && usize::try_from(h.part_count).unwrap() == parts
            && h.data.is_empty()));

        let entries = vault.ai_entries(&conv).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].json.as_str(), json);
        vault.lock();
        vault.unlock(PW).unwrap();
        assert_eq!(vault.ai_entries(&conv).unwrap()[0].json.as_str(), json);
        assert!(cached_messages(&vault).iter().all(|h| h.data.is_empty()));
    }

    #[test]
    fn the_split_respects_the_limit_for_every_alignment() {
        let (mut vault, _clock) = vault();
        let conv = conversation(&mut vault, "t");
        let entry_id = "0192f0aa-1111-7000-8000-000000000001";
        for lead in 0..8 {
            for filler in ['日', '😀', '"', '\u{1}', 'x'] {
                let json: String = std::iter::repeat_n('x', lead)
                    .chain(std::iter::repeat_n(filler, 30_000))
                    .collect();
                let slices = split_entry(&conv, entry_id, &json).unwrap();
                assert_eq!(slices.concat(), json);
                for (part, slice) in slices.iter().enumerate() {
                    let item = Item::AiMessage(AiMessage {
                        conversation_id: conv.clone(),
                        entry_id: entry_id.into(),
                        part: u32::try_from(part).unwrap(),
                        part_count: u32::try_from(slices.len()).unwrap(),
                        data: (*slice).into(),
                        updated_at: i64::MAX,
                    });
                    assert!(item.to_plaintext().unwrap().len() <= AI_PART_MAX_BYTES);
                }
            }
        }
    }

    #[test]
    fn memory_holds_no_message_data() {
        let (mut vault, _clock) = vault();
        let conv = conversation(&mut vault, "t");
        let secret = "the-conversation-secret-text";
        vault
            .ai_append_entry(&conv, &format!(r#"{{"role":"user","text":"{secret}"}}"#))
            .unwrap();
        let direct = vault
            .put(
                None,
                Item::AiMessage(AiMessage {
                    conversation_id: conv.clone(),
                    entry_id: "x".into(),
                    part_count: 1,
                    data: secret.into(),
                    ..AiMessage::default()
                }),
            )
            .unwrap();
        for (_, item) in vault.items() {
            assert!(!format!("{item:?}").contains(secret));
            assert!(!serde_json::to_string(item).unwrap().contains(secret));
        }
        assert_eq!(
            vault.get(&direct).unwrap().as_ai_message().unwrap().data,
            ""
        );
        vault.lock();
        vault.unlock(PW).unwrap();
        assert_eq!(cached_messages(&vault).len(), 2);
        for (_, item) in vault.items() {
            assert!(!serde_json::to_string(item).unwrap().contains(secret));
        }
        assert!(vault.ai_entries(&conv).unwrap()[0].json.contains(secret));
    }

    #[test]
    fn entry_ids_increase_even_within_one_millisecond() {
        let (mut vault, _clock) = vault();
        let conv = conversation(&mut vault, "t");
        let mut previous = String::new();
        for i in 0..500 {
            let id = vault
                .ai_append_entry(&conv, &format!(r#"{{"n":{i}}}"#))
                .unwrap();
            assert!(id > previous, "{id} <= {previous}");
            assert_eq!(Uuid::parse_str(&id).unwrap().get_version_num(), 7);
            previous = id;
        }
        let entries = vault.ai_entries(&conv).unwrap();
        assert_eq!(entries.len(), 500);
        for (i, e) in entries.iter().enumerate() {
            assert_eq!(e.json.as_str(), format!(r#"{{"n":{i}}}"#));
        }
    }

    #[test]
    fn entry_ids_stay_above_ids_from_a_clock_that_runs_ahead() {
        let (mut vault, clock) = vault();
        let conv = conversation(&mut vault, "t");
        let ahead = vault.ai_append_entry(&conv, "{}").unwrap();
        clock.advance(-86_400_000);
        let next = vault.ai_append_entry(&conv, "{}").unwrap();
        assert!(next > ahead);
        assert_eq!(Uuid::parse_str(&next).unwrap().get_version_num(), 7);
        let all = vault.ai_entries(&conv).unwrap();
        assert_eq!(
            all.iter().map(|e| e.entry_id.as_str()).collect::<Vec<_>>(),
            [ahead.as_str(), next.as_str()]
        );
    }

    #[test]
    fn successor_counts_up_and_carries() {
        let at = |counter: u128, millis: u128| {
            Uuid::from_u128(
                (millis << 80)
                    | (0x7 << 76)
                    | ((counter >> 62) << 64)
                    | (0b10 << 62)
                    | (counter & ((1 << 62) - 1)),
            )
        };
        let one = successor(at(41, 1000));
        assert_eq!(one, at(42, 1000));
        assert_eq!(successor(at((1 << 62) - 1, 1000)), at(1 << 62, 1000));
        assert_eq!(successor(at((1 << 74) - 1, 1000)), at(0, 1001));
        for u in [one, successor(at((1 << 74) - 1, 1000))] {
            assert_eq!(u.get_version_num(), 7);
            assert_eq!(u.get_variant(), uuid::Variant::RFC4122);
        }
        let v4 = Uuid::parse_str("f81d4fae-7dec-41d0-a765-00a0c91e6bf6").unwrap();
        assert!(successor(v4) > v4);
        assert!(next_entry_id(-5, None).is_ok());
    }

    #[test]
    fn incomplete_entries_are_skipped_until_the_rest_arrives() {
        let (mut vault, _clock) = vault();
        let conv = conversation(&mut vault, "t");
        let json = serde_json::to_string(&json!({"text": nasty(60_000)})).unwrap();
        let first = vault.ai_append_entry(&conv, r#"{"n":1}"#).unwrap();
        let big = vault.ai_append_entry(&conv, &json).unwrap();
        let last = vault.ai_append_entry(&conv, r#"{"n":3}"#).unwrap();
        let ids = |v: &Vault| -> Vec<String> {
            v.ai_entries(&conv)
                .unwrap()
                .into_iter()
                .map(|e| e.entry_id)
                .collect()
        };
        assert_eq!(ids(&vault), [first.clone(), big.clone(), last.clone()]);

        // Hide the second part of the big entry, as if it had not been synced yet.
        let (hidden_id, hidden) = {
            let (id, item) = vault
                .items()
                .find(|(_, i)| {
                    i.as_ai_message()
                        .is_some_and(|m| m.entry_id == big && m.part == 1)
                })
                .unwrap();
            (id.to_owned(), item.clone())
        };
        vault.unlocked.as_mut().unwrap().items.remove(&hidden_id);
        assert_eq!(ids(&vault), [first.clone(), last.clone()]);

        vault
            .unlocked
            .as_mut()
            .unwrap()
            .items
            .insert(hidden_id, hidden);
        assert_eq!(ids(&vault), [first.clone(), big.clone(), last.clone()]);
        assert_eq!(vault.ai_entries(&conv).unwrap()[1].json.as_str(), json);

        // A part that cannot be read (here: its row is gone) skips the entry without failing.
        let other = {
            let (id, _) = vault
                .items()
                .find(|(_, i)| {
                    i.as_ai_message()
                        .is_some_and(|m| m.entry_id == big && m.part == 0)
                })
                .unwrap();
            id.to_owned()
        };
        vault
            .store
            .upsert_item_row(&ItemRow {
                id: other,
                envelope: Some(
                    r#"{"v":1,"n":"AAAAAAAAAAAAAAAA","c":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}"#
                        .into(),
                ),
                revision: 0,
                deleted: false,
                dirty: false,
                updated_at: 1,
            })
            .unwrap();
        assert_eq!(ids(&vault), [first, last]);
    }

    #[test]
    fn inconsistent_or_duplicated_parts_do_not_confuse_the_join() {
        let (mut vault, _clock) = vault();
        let conv = conversation(&mut vault, "t");
        let id = vault.ai_append_entry(&conv, r#"{"n":1}"#).unwrap();
        for _ in 0..2 {
            vault
                .put(
                    None,
                    Item::AiMessage(AiMessage {
                        conversation_id: conv.clone(),
                        entry_id: "zzz-two-part".into(),
                        part: 0,
                        part_count: 2,
                        data: "x".into(),
                        ..AiMessage::default()
                    }),
                )
                .unwrap();
        }
        vault
            .put(
                None,
                Item::AiMessage(AiMessage {
                    conversation_id: conv.clone(),
                    entry_id: "zzz-liar".into(),
                    part: 0,
                    part_count: 1,
                    data: "x".into(),
                    ..AiMessage::default()
                }),
            )
            .unwrap();
        vault
            .put(
                None,
                Item::AiMessage(AiMessage {
                    conversation_id: conv.clone(),
                    entry_id: "zzz-liar".into(),
                    part: 1,
                    part_count: 2,
                    data: "y".into(),
                    ..AiMessage::default()
                }),
            )
            .unwrap();
        vault
            .put(
                None,
                Item::AiMessage(AiMessage {
                    conversation_id: conv.clone(),
                    entry_id: "zzz-zero".into(),
                    ..AiMessage::default()
                }),
            )
            .unwrap();
        let entries = vault.ai_entries(&conv).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].entry_id, id);
    }

    #[test]
    fn reading_from_an_entry_is_the_tail_of_reading_them_all() {
        let (mut vault, _clock) = vault();
        let conv = conversation(&mut vault, "t");
        let other = conversation(&mut vault, "other");
        let part = |vault: &mut Vault, entry_id: &str, part: u32, part_count: u32| {
            vault
                .put(
                    None,
                    Item::AiMessage(AiMessage {
                        conversation_id: conv.clone(),
                        entry_id: entry_id.into(),
                        part,
                        part_count,
                        data: format!(r#"{{"entry":"{entry_id}","part":{part}}}"#),
                        ..AiMessage::default()
                    }),
                )
                .unwrap()
        };
        part(&mut vault, "e1", 0, 1);
        part(&mut vault, "e2", 0, 2);
        part(&mut vault, "e3", 1, 2);
        part(&mut vault, "e3", 0, 2);
        part(&mut vault, "e4", 0, 1);
        part(&mut vault, "e4", 0, 1);
        part(&mut vault, "e5", 0, 1);
        part(&mut vault, "e5", 1, 2);
        part(&mut vault, "e6", 0, 0);
        let unreadable = part(&mut vault, "e7", 0, 1);
        vault
            .store
            .upsert_item_row(&ItemRow {
                id: unreadable,
                envelope: Some(
                    r#"{"v":1,"n":"AAAAAAAAAAAAAAAA","c":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}"#
                        .into(),
                ),
                revision: 0,
                deleted: false,
                dirty: false,
                updated_at: 1,
            })
            .unwrap();
        part(&mut vault, "e8", 0, 1);
        vault.ai_append_entry(&other, "{}").unwrap();

        let all = vault.ai_entries(&conv).unwrap();
        assert_eq!(
            all.iter().map(|e| e.entry_id.as_str()).collect::<Vec<_>>(),
            ["e1", "e3", "e4", "e8"]
        );
        for from in [
            "", "e0", "e1", "e15", "e2", "e3", "e4", "e5", "e6", "e7", "e8", "e9", "f",
        ] {
            let tail: Vec<StoredEntry> = all
                .iter()
                .filter(|e| e.entry_id.as_str() >= from)
                .cloned()
                .collect();
            assert_eq!(vault.ai_entries_from(&conv, from).unwrap(), tail, "{from}");
        }
        assert!(vault.ai_entries_from("missing", "").unwrap().is_empty());
        vault.lock();
        assert!(matches!(
            vault.ai_entries_from(&conv, "e1"),
            Err(Error::Locked)
        ));
    }

    #[test]
    fn reading_from_an_entry_decrypts_none_of_the_earlier_parts() {
        let (mut vault, _clock) = vault();
        let conv = conversation(&mut vault, "t");
        let big = serde_json::to_string(&json!({"text": nasty(60_000)})).unwrap();
        for i in 0..200 {
            let json = if i % 10 == 0 {
                big.clone()
            } else {
                format!(r#"{{"n":{i}}}"#)
            };
            vault.ai_append_entry(&conv, &json).unwrap();
        }
        let from = vault.ai_append_entry(&conv, &big).unwrap();
        let last = vault.ai_append_entry(&conv, r#"{"n":"last"}"#).unwrap();
        let parts = |entry_id: &str| {
            cached_messages(&vault)
                .iter()
                .filter(|m| m.entry_id == entry_id)
                .count()
        };
        let tail_parts = parts(&from) + parts(&last);
        assert!(tail_parts >= 3, "{tail_parts} parts");

        let before = vault.ai_parts_read();
        let tail = vault.ai_entries_from(&conv, &from).unwrap();
        assert_eq!(vault.ai_parts_read() - before, tail_parts);
        assert_eq!(
            tail.iter().map(|e| e.entry_id.as_str()).collect::<Vec<_>>(),
            [from.as_str(), last.as_str()]
        );
        assert_eq!(tail[0].json.as_str(), big);

        let before = vault.ai_parts_read();
        let after_last = successor(Uuid::parse_str(&last).unwrap()).to_string();
        assert!(
            vault
                .ai_entries_from(&conv, &after_last)
                .unwrap()
                .is_empty()
        );
        assert_eq!(vault.ai_parts_read(), before);

        let before = vault.ai_parts_read();
        assert_eq!(vault.ai_entries(&conv).unwrap().len(), 202);
        assert_eq!(
            vault.ai_parts_read() - before,
            cached_messages(&vault).len()
        );
    }

    #[test]
    fn a_created_conversation_holds_its_entries_in_order() {
        let (mut vault, clock) = vault();
        let original = conversation(&mut vault, "original");
        vault.ai_append_entry(&original, r#"{"n":0}"#).unwrap();
        let big = serde_json::to_string(&json!({"text": nasty(60_000)})).unwrap();
        let jsons = [r#"{"n":1}"#, big.as_str(), r#"{"n":3}"#];
        let pending = vault.pending_count();
        clock.advance(5_000);
        let (id, entry_ids) = vault
            .ai_create_conversation(
                AiConversation {
                    title: "fork".into(),
                    pinned: true,
                    context_start: Some("stale".into()),
                    ..AiConversation::default()
                },
                &jsons,
                Some(1),
            )
            .unwrap();

        let item = vault
            .get(&id)
            .unwrap()
            .as_ai_conversation()
            .unwrap()
            .clone();
        assert_eq!((item.title.as_str(), item.pinned), ("fork", true));
        assert_eq!(item.context_start.as_ref(), Some(&entry_ids[1]));
        assert_eq!(item.updated_at, 1_700_000_005_000);
        assert_eq!(vault.ai_last_activity(&id), 1_700_000_005_000);
        assert_eq!(entry_ids.len(), 3);
        assert!(entry_ids.windows(2).all(|w| w[0] < w[1]));
        for entry_id in &entry_ids {
            assert_eq!(Uuid::parse_str(entry_id).unwrap().get_version_num(), 7);
        }
        let stored = vault.ai_entries(&id).unwrap();
        assert_eq!(
            stored
                .iter()
                .map(|e| e.entry_id.clone())
                .collect::<Vec<_>>(),
            entry_ids
        );
        assert_eq!(
            stored.iter().map(|e| e.json.as_str()).collect::<Vec<_>>(),
            jsons
        );
        let parts = cached_messages(&vault)
            .iter()
            .filter(|m| m.conversation_id == id)
            .count();
        assert!(parts >= 4, "{parts} parts");
        assert_eq!(
            vault.pending_count(),
            pending + 1 + u64::try_from(parts).unwrap()
        );
        let row = vault.store.item_row(&id).unwrap().unwrap();
        assert!(row.dirty && !row.deleted && row.revision == 0);
        assert_eq!(vault.ai_entries(&original).unwrap().len(), 1);

        let next = vault.ai_append_entry(&id, "{}").unwrap();
        assert!(next > entry_ids[2]);
        let (empty, none) = vault
            .ai_create_conversation(AiConversation::default(), &[], Some(0))
            .unwrap();
        assert!(none.is_empty() && vault.ai_entries(&empty).unwrap().is_empty());
        let empty = vault.get(&empty).unwrap().as_ai_conversation().unwrap();
        assert_eq!(empty.context_start, None);

        vault.lock();
        assert!(matches!(
            vault.ai_create_conversation(AiConversation::default(), &jsons, None),
            Err(Error::Locked)
        ));
        vault.unlock(PW).unwrap();
        assert_eq!(vault.ai_entries(&id).unwrap().len(), 4);
        assert_eq!(vault.ai_entries(&id).unwrap()[1].json.as_str(), big);
    }

    #[test]
    fn append_needs_a_conversation_and_an_unlocked_vault() {
        let (mut vault, _clock) = vault();
        assert!(matches!(
            vault.ai_append_entry("missing", "{}"),
            Err(Error::ItemNotFound(_))
        ));
        let host = vault
            .put(None, Item::Host(crate::model::Host::default()))
            .unwrap();
        assert!(matches!(
            vault.ai_append_entry(&host, "{}"),
            Err(Error::ItemNotFound(_))
        ));
        let conv = conversation(&mut vault, "t");
        let pending = vault.pending_count();
        vault.lock();
        assert!(matches!(
            vault.ai_append_entry(&conv, "{}"),
            Err(Error::Locked)
        ));
        assert!(matches!(vault.ai_entries(&conv), Err(Error::Locked)));
        assert!(matches!(
            vault.ai_delete_conversation(&conv),
            Err(Error::Locked)
        ));
        assert!(matches!(vault.skill_delete("x"), Err(Error::Locked)));
        assert!(matches!(vault.ai_memories_delete_all(), Err(Error::Locked)));
        assert_eq!(vault.ai_last_activity(&conv), 0);
        vault.unlock(PW).unwrap();
        assert_eq!(vault.pending_count(), pending);
    }

    #[test]
    fn appended_parts_are_dirty_and_last_activity_follows_them() {
        let (mut vault, clock) = vault();
        let conv = conversation(&mut vault, "t");
        let created = vault.get(&conv).unwrap().updated_at();
        assert_eq!(vault.ai_last_activity(&conv), created);
        assert_eq!(vault.ai_last_activity("unknown"), 0);

        let before = vault.pending_count();
        clock.advance(5_000);
        vault.ai_append_entry(&conv, r#"{"n":1}"#).unwrap();
        assert_eq!(vault.pending_count(), before + 1);
        assert_eq!(vault.ai_last_activity(&conv), created + 5_000);

        let other = conversation(&mut vault, "other");
        clock.advance(5_000);
        vault.ai_append_entry(&other, r#"{"n":2}"#).unwrap();
        assert_eq!(vault.ai_last_activity(&conv), created + 5_000);
        assert_eq!(vault.ai_entries(&conv).unwrap().len(), 1);
        assert_eq!(vault.ai_entries(&other).unwrap().len(), 1);

        clock.advance(5_000);
        let mut item = vault.get(&conv).unwrap().clone();
        if let Item::AiConversation(c) = &mut item {
            c.pinned = true;
        }
        vault.put(Some(&conv), item).unwrap();
        assert_eq!(vault.ai_last_activity(&conv), created + 15_000);
    }

    #[test]
    fn deleting_a_conversation_tombstones_every_part() {
        let (mut vault, clock) = vault();
        let conv = conversation(&mut vault, "doomed");
        let keep = conversation(&mut vault, "kept");
        let json = serde_json::to_string(&json!({"text": nasty(70_000)})).unwrap();
        vault.ai_append_entry(&conv, &json).unwrap();
        vault.ai_append_entry(&conv, r#"{"n":2}"#).unwrap();
        vault.ai_append_entry(&keep, r#"{"n":3}"#).unwrap();
        let part_ids: Vec<String> = vault
            .items()
            .filter(|(_, i)| i.as_ai_message().is_some_and(|m| m.conversation_id == conv))
            .map(|(id, _)| id.to_owned())
            .collect();
        assert!(part_ids.len() >= 4, "{} parts", part_ids.len());

        clock.advance(1_000);
        vault.ai_delete_conversation(&conv).unwrap();
        assert!(vault.get(&conv).is_none());
        assert!(vault.ai_entries(&conv).unwrap().is_empty());
        assert_eq!(vault.ai_last_activity(&conv), 0);
        for id in part_ids.iter().chain([&conv]) {
            assert!(vault.get(id).is_none());
            let row = vault.store.item_row(id).unwrap().unwrap();
            assert!(row.deleted && row.dirty && row.envelope.is_none(), "{id}");
        }
        assert!(vault.get(&keep).is_some());
        assert_eq!(vault.ai_entries(&keep).unwrap().len(), 1);
        assert!(matches!(
            vault.ai_delete_conversation(&conv),
            Err(Error::ItemNotFound(_))
        ));
        let host = vault
            .put(None, Item::Host(crate::model::Host::default()))
            .unwrap();
        assert!(matches!(
            vault.ai_delete_conversation(&host),
            Err(Error::InvalidItem(_))
        ));
        assert!(vault.get(&host).is_some());
    }

    #[test]
    fn deleting_entries_from_one_removes_it_and_every_later_entry() {
        let (mut vault, clock) = vault();
        let conv = conversation(&mut vault, "edit");
        let other = conversation(&mut vault, "other");
        let first = vault.ai_append_entry(&conv, r#"{"n":1}"#).unwrap();
        let json = serde_json::to_string(&json!({"text": nasty(70_000)})).unwrap();
        let second = vault.ai_append_entry(&conv, &json).unwrap();
        vault.ai_append_entry(&conv, r#"{"n":3}"#).unwrap();
        vault.ai_append_entry(&other, r#"{"n":4}"#).unwrap();
        let parts_of = |vault: &Vault, entry: &str| -> Vec<String> {
            vault
                .items()
                .filter(|(_, i)| i.as_ai_message().is_some_and(|m| m.entry_id == entry))
                .map(|(id, _)| id.to_owned())
                .collect()
        };
        let second_parts = parts_of(&vault, &second);
        assert!(second_parts.len() >= 2);

        clock.advance(1_000);
        assert_eq!(vault.ai_delete_entries_from(&conv, &second).unwrap(), 2);
        let left = vault.ai_entries(&conv).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].entry_id, first);
        for id in &second_parts {
            let row = vault.store.item_row(id).unwrap().unwrap();
            assert!(row.deleted && row.dirty && row.envelope.is_none(), "{id}");
        }
        assert_eq!(vault.ai_entries(&other).unwrap().len(), 1);
        assert!(vault.get(&conv).is_some());

        let next = vault.ai_append_entry(&conv, r#"{"n":5}"#).unwrap();
        assert!(next > second);

        assert!(matches!(
            vault.ai_delete_entries_from(&conv, &second),
            Err(Error::ItemNotFound(_))
        ));
        assert!(matches!(
            vault.ai_delete_entries_from("missing", &first),
            Err(Error::ItemNotFound(_))
        ));
        vault.lock();
        assert!(matches!(
            vault.ai_delete_entries_from(&conv, &first),
            Err(Error::Locked)
        ));
    }

    #[test]
    fn orphaned_parts_are_deleted_too() {
        let (mut vault, _clock) = vault();
        let conv = conversation(&mut vault, "t");
        vault.ai_append_entry(&conv, "{}").unwrap();
        vault.delete(&conv).unwrap();
        assert!(vault.ai_last_activity(&conv) > 0);
        vault.ai_delete_conversation(&conv).unwrap();
        assert_eq!(vault.ai_last_activity(&conv), 0);
        assert!(matches!(
            vault.ai_delete_conversation(&conv),
            Err(Error::ItemNotFound(_))
        ));
    }

    #[test]
    fn sweeping_deletes_the_parts_of_deleted_conversations_only() {
        let (mut vault, clock) = vault();
        let deleted = conversation(&mut vault, "deleted");
        let live = conversation(&mut vault, "live");
        vault.ai_append_entry(&deleted, "{}").unwrap();
        vault.ai_append_entry(&deleted, "{}").unwrap();
        vault.ai_append_entry(&live, "{}").unwrap();
        let stray = vault
            .put(
                None,
                Item::AiMessage(AiMessage {
                    conversation_id: "0192f0aa-0000-7000-8000-00000000abcd".into(),
                    entry_id: "0192f0aa-1111-7000-8000-000000000001".into(),
                    part: 0,
                    part_count: 1,
                    data: "{}".into(),
                    ..AiMessage::default()
                }),
            )
            .unwrap();
        clock.advance(1_000);
        vault.delete(&deleted).unwrap();
        let parts = |v: &Vault, c: &str| {
            v.items()
                .filter_map(|(id, i)| {
                    i.as_ai_message()
                        .filter(|m| m.conversation_id == c)
                        .map(|_| id.to_owned())
                })
                .collect::<Vec<_>>()
        };
        let orphans = parts(&vault, &deleted);
        assert_eq!(orphans.len(), 2);

        assert_eq!(vault.ai_sweep_orphaned_parts().unwrap(), 2);
        assert!(parts(&vault, &deleted).is_empty());
        for id in &orphans {
            let row = vault.store.item_row(id).unwrap().unwrap();
            assert!(row.deleted && row.dirty && row.envelope.is_none(), "{id}");
        }
        assert_eq!(parts(&vault, &live).len(), 1);
        assert!(vault.get(&stray).is_some());
        assert_eq!(vault.ai_sweep_orphaned_parts().unwrap(), 0);
        vault.lock();
        assert!(matches!(
            vault.ai_sweep_orphaned_parts(),
            Err(Error::Locked)
        ));
    }

    #[test]
    fn last_activities_match_each_conversations_own_reading() {
        let (mut vault, clock) = vault();
        let busy = conversation(&mut vault, "busy");
        let quiet = conversation(&mut vault, "quiet");
        clock.advance(1_000);
        vault.ai_append_entry(&busy, "{}").unwrap();
        clock.advance(1_000);
        vault.ai_append_entry(&busy, "{}").unwrap();
        let all = vault.ai_last_activities();
        for id in [&busy, &quiet] {
            assert_eq!(all[id.as_str()], vault.ai_last_activity(id), "{id}");
        }
        assert!(all[busy.as_str()] > all[quiet.as_str()]);
        assert!(!all.contains_key("unknown"));
    }

    #[test]
    fn deleting_a_skill_deletes_its_files() {
        let (mut vault, _clock) = vault();
        let skill = vault
            .put(
                None,
                Item::Skill(Skill {
                    name: "nginx".into(),
                    description: "d".into(),
                    enabled: true,
                    ..Skill::default()
                }),
            )
            .unwrap();
        let other = vault
            .put(
                None,
                Item::Skill(Skill {
                    name: "other".into(),
                    ..Skill::default()
                }),
            )
            .unwrap();
        let file = |skill_id: &str, path: &str| {
            Item::SkillFile(SkillFile {
                skill_id: skill_id.into(),
                path: path.into(),
                content: "text".into(),
                ..SkillFile::default()
            })
        };
        let f1 = vault.put(None, file(&skill, "SKILL.md")).unwrap();
        let f2 = vault.put(None, file(&skill, "references/a.md")).unwrap();
        let f3 = vault.put(None, file(&other, "SKILL.md")).unwrap();
        assert_eq!(vault.skills().len(), 2);
        assert_eq!(vault.skill_files(&skill).len(), 2);

        vault.skill_delete(&skill).unwrap();
        assert_eq!(vault.skills().len(), 1);
        assert!(vault.skill_files(&skill).is_empty());
        assert_eq!(vault.skill_files(&other).len(), 1);
        for id in [&skill, &f1, &f2] {
            assert!(vault.get(id).is_none());
            assert!(vault.store.item_row(id).unwrap().unwrap().deleted);
        }
        assert!(vault.get(&f3).is_some());
        assert!(matches!(
            vault.skill_delete(&skill),
            Err(Error::ItemNotFound(_))
        ));
        assert!(matches!(
            vault.skill_delete(&f3),
            Err(Error::InvalidItem(_))
        ));
    }

    #[test]
    fn memories_list_oldest_first_and_delete_together() {
        let (mut vault, _clock) = vault();
        let memory = |name: &str| {
            Item::AiMemory(AiMemory {
                name: name.into(),
                content: "text".into(),
                ..AiMemory::default()
            })
        };
        let first = vault.put(None, memory("first")).unwrap();
        let second = vault.put(None, memory("second")).unwrap();
        let skill = vault.put(None, Item::Skill(Skill::default())).unwrap();
        vault.put(Some(&first), memory("first, edited")).unwrap();
        let names: Vec<String> = vault
            .ai_memories()
            .into_iter()
            .map(|(_, m)| m.name)
            .collect();
        assert_eq!(names, ["first, edited", "second"]);

        assert_eq!(vault.ai_memories_delete_all().unwrap(), 2);
        assert!(vault.ai_memories().is_empty());
        for id in [&first, &second] {
            assert!(vault.store.item_row(id).unwrap().unwrap().deleted);
        }
        assert!(vault.get(&skill).is_some());
        assert_eq!(vault.ai_memories_delete_all().unwrap(), 0);
    }

    #[test]
    fn typed_accessors_return_their_own_kind() {
        let (mut vault, _clock) = vault();
        vault
            .put(
                None,
                Item::AiProvider(AiProvider {
                    name: "p".into(),
                    models: vec![AiModel {
                        id: "m".into(),
                        ..AiModel::default()
                    }],
                    ..AiProvider::default()
                }),
            )
            .unwrap();
        vault
            .put(None, Item::SearchProvider(SearchProvider::default()))
            .unwrap();
        vault
            .put(
                None,
                Item::McpServer(McpServer {
                    name: "m".into(),
                    ..McpServer::default()
                }),
            )
            .unwrap();
        conversation(&mut vault, "c");
        assert_eq!(vault.ai_providers().len(), 1);
        assert_eq!(vault.ai_providers()[0].1.models[0].id, "m");
        assert_eq!(vault.search_providers().len(), 1);
        assert_eq!(vault.mcp_servers().len(), 1);
        assert_eq!(vault.ai_conversations().len(), 1);
        assert!(vault.skills().is_empty());
        assert_eq!(
            (
                AiProtocol::default(),
                AiAuthHeader::default(),
                SearchKind::default()
            ),
            (
                AiProtocol::ChatCompletions,
                AiAuthHeader::XApiKey,
                SearchKind::Brave
            )
        );
        assert_eq!(McpTransport::default().kind_str(), "stdio");
    }

    #[test]
    fn a_providers_api_key_never_appears_in_debug_or_the_store() {
        let (mut vault, _clock) = vault();
        let key = "sk-test-0123456789-very-secret";
        let id = vault
            .put(
                None,
                Item::AiProvider(AiProvider {
                    name: "openai".into(),
                    api_key: Zeroizing::new(key.into()),
                    ..AiProvider::default()
                }),
            )
            .unwrap();
        let provider = vault.ai_providers().remove(0).1;
        for text in [
            format!("{provider:?}"),
            format!("{:?}", Item::AiProvider(provider.clone())),
            format!("{:?}", vault.ai_providers()),
            format!("{:?}", vault.get(&id)),
        ] {
            assert!(!text.contains(key), "{text}");
            assert!(text.contains("<redacted>"));
        }
        assert_eq!(provider.api_key.as_str(), key);
        let row = vault.store.item_row(&id).unwrap().unwrap();
        assert!(!row.envelope.unwrap().contains("sk-test"));
    }

    #[test]
    fn tombstone_skips_missing_and_deleted_rows() {
        let (mut vault, clock) = vault();
        let t0 = clock.now_ms();
        let conv = conversation(&mut vault, "temp");
        let mut row = vault.store.item_row(&conv).unwrap().unwrap();
        row.revision = 4;
        row.dirty = false;
        row.updated_at = t0 + 500;
        vault.store.upsert_item_row(&row).unwrap();

        vault
            .tombstone(&[conv.clone(), "missing-id".into()])
            .unwrap();
        let tomb = vault.store.item_row(&conv).unwrap().unwrap();
        assert_eq!(
            (tomb.revision, tomb.dirty, tomb.deleted, tomb.updated_at),
            (4, true, true, t0 + 501)
        );
        assert!(tomb.envelope.is_none());
        assert!(vault.store.item_row("missing-id").unwrap().is_none());

        clock.advance(10_000);
        vault.tombstone(std::slice::from_ref(&conv)).unwrap();
        assert_eq!(vault.store.item_row(&conv).unwrap().unwrap(), tomb);
    }

    #[track_caller]
    fn assert_append(vault: &Vault, before: AiEntriesStamp) -> AiEntriesStamp {
        let now = vault.ai_entries_stamp();
        assert_ne!(now.version, before.version, "the change is counted");
        assert_eq!(now.rewrite_version, before.rewrite_version, "an append");
        now
    }

    #[track_caller]
    fn assert_rewrite(vault: &Vault, before: AiEntriesStamp) -> AiEntriesStamp {
        let now = vault.ai_entries_stamp();
        assert_ne!(now.version, before.version, "the change is counted");
        assert_ne!(now.rewrite_version, before.rewrite_version, "a rewrite");
        now
    }

    fn long_entry() -> String {
        let body = "x".repeat(AI_PART_MAX_BYTES + 1024);
        format!(r#"{{"body":"{body}"}}"#)
    }

    fn part_ids(vault: &Vault, conversation_id: &str) -> Vec<String> {
        vault
            .message_headers(conversation_id)
            .map(|(id, _)| id.to_owned())
            .collect()
    }

    #[test]
    fn local_changes_to_message_parts_move_the_entries_stamp() {
        let (mut vault, clock) = vault();
        let conv = conversation(&mut vault, "local");
        let s = vault.ai_entries_stamp();
        vault
            .put(None, crate::test_support::host_item("web"))
            .unwrap();
        assert_eq!(vault.ai_entries_stamp(), s, "other items are not counted");

        clock.advance(1);
        let e1 = vault.ai_append_entry(&conv, r#"{"n":1}"#).unwrap();
        let s = assert_append(&vault, s);
        clock.advance(1);
        let e2 = vault.ai_append_entry(&conv, &long_entry()).unwrap();
        assert_eq!(part_ids(&vault, &conv).len(), 3);
        let s = assert_append(&vault, s);

        let before = vault.ai_parts_read();
        let after = vault.ai_entries_after(&conv, &e1).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].entry_id, e2);
        assert_eq!(vault.ai_parts_read() - before, 2);
        let before = vault.ai_parts_read();
        assert_eq!(
            vault.ai_entry_ids_from(&conv, None).unwrap(),
            [e1.clone(), e2.clone()]
        );
        assert_eq!(
            vault.ai_entry_ids_from(&conv, Some(&e2)).unwrap(),
            std::slice::from_ref(&e2)
        );
        assert_eq!(vault.ai_parts_read(), before, "ids come from the headers");

        clock.advance(1);
        let (fork, _) = vault
            .ai_create_conversation(
                AiConversation::default(),
                &[r#"{"n":1}"#, &long_entry()],
                None,
            )
            .unwrap();
        let s = assert_append(&vault, s);

        vault.ai_delete_entries_from(&conv, &e2).unwrap();
        let s = assert_rewrite(&vault, s);

        let fork_parts = part_ids(&vault, &fork);
        vault.delete(&fork_parts[0]).unwrap();
        let s = assert_rewrite(&vault, s);
        vault.ai_delete_conversation(&fork).unwrap();
        let s = assert_rewrite(&vault, s);

        // Without its conversation, the remaining part goes in the sweep.
        vault.delete(&conv).unwrap();
        assert_eq!(vault.ai_entries_stamp(), s);
        assert_eq!(vault.ai_sweep_orphaned_parts().unwrap(), 1);
        assert_rewrite(&vault, s);
    }

    #[test]
    fn message_parts_from_a_sync_pull_move_the_entries_stamp() {
        fn pull(vault: &mut Vault, rows: &[ItemRow]) {
            vault
                .sync_transaction(|tx, _, _| {
                    for row in rows {
                        tx.upsert_item_row(row)?;
                    }
                    Ok((rows.iter().map(|r| r.id.clone()).collect(), ()))
                })
                .unwrap();
        }
        fn sealed(vault: &Vault, conv: &str, entry_id: &str, json: &str) -> Vec<ItemRow> {
            let key = &vault.unlocked.as_ref().unwrap().vault_key;
            seal_entry(key, conv, entry_id, json, vault.clock.now_ms())
                .unwrap()
                .into_iter()
                .map(|(row, _)| row)
                .collect()
        }

        let (mut vault, clock) = vault();
        let conv = conversation(&mut vault, "synced");
        clock.advance(1);
        let e1 = vault.ai_append_entry(&conv, r#"{"n":1}"#).unwrap();
        let s = vault.ai_entries_stamp();

        clock.advance(1);
        let e2 = next_entry_id(clock.now_ms(), Some(&e1)).unwrap();
        let rows = sealed(&vault, &conv, &e2, r#"{"n":2}"#);
        pull(&mut vault, &rows);
        let s = assert_append(&vault, s);

        // The same part again replaces the copy in the map.
        pull(&mut vault, &rows);
        let s = assert_rewrite(&vault, s);

        let older = next_entry_id(clock.now_ms() - 60_000, None).unwrap();
        assert!(older < e1);
        let rows = sealed(&vault, &conv, &older, r#"{"n":0}"#);
        pull(&mut vault, &rows);
        let s = assert_rewrite(&vault, s);

        clock.advance(1);
        let e3 = next_entry_id(clock.now_ms(), Some(&e2)).unwrap();
        let rows = sealed(&vault, &conv, &e3, &long_entry());
        assert_eq!(rows.len(), 2);
        pull(&mut vault, &rows[..1]);
        let s = assert_rewrite(&vault, s);
        pull(&mut vault, &rows[1..]);
        let s = assert_rewrite(&vault, s);
        assert_eq!(
            vault.ai_entry_ids_from(&conv, None).unwrap(),
            [older, e1, e2, e3]
        );

        pull(
            &mut vault,
            &[ItemRow::tombstone(rows[0].id.clone(), 1, clock.now_ms())],
        );
        assert_rewrite(&vault, s);
    }

    #[test]
    fn the_entries_stamp_never_repeats_after_a_lock() {
        let (mut vault, clock) = vault();
        let conv = conversation(&mut vault, "locked");
        vault.ai_append_entry(&conv, r#"{"n":1}"#).unwrap();
        clock.advance(1);
        let e2 = vault.ai_append_entry(&conv, r#"{"n":2}"#).unwrap();
        let cached = vault.ai_entries_stamp();
        vault.ai_delete_entries_from(&conv, &e2).unwrap();
        vault.lock();
        vault.unlock(PW).unwrap();
        clock.advance(1);
        vault.ai_append_entry(&conv, r#"{"n":3}"#).unwrap();
        // Counted again from zero at unlock, these would be back at `cached`, with a different
        // second entry.
        let now = vault.ai_entries_stamp();
        assert_ne!(now.version, cached.version);
        assert_ne!(now.rewrite_version, cached.rewrite_version);
    }
}
