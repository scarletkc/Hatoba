use std::collections::BTreeMap;
use std::ops::Deref;
use std::sync::atomic::{AtomicU64, Ordering};

use zeroize::Zeroize;

use crate::model::Item;
use crate::vault_ai::AiEntriesStamp;

/// One source for the whole process: a map made at the next unlock starts above every value an
/// earlier map handed out, so a stamp kept across a lock never matches.
static AI_VERSIONS: AtomicU64 = AtomicU64::new(1);

fn next_ai_version() -> u64 {
    AI_VERSIONS.fetch_add(1, Ordering::Relaxed)
}

/// The decrypted items of an unlocked vault. Reads go through `Deref`; every write goes through
/// [`insert`](Self::insert), [`insert_entry`](Self::insert_entry) or [`remove`](Self::remove),
/// which count the changes to AI message parts that [`AiEntriesStamp`] reports.
pub(crate) struct ItemMap {
    map: BTreeMap<String, Item>,
    ai_version: u64,
    ai_rewrite_version: u64,
    /// At least every conversation's newest entry id: a delete leaves it, which can only turn a
    /// later append into a rewrite.
    newest_entry: Option<String>,
}

impl ItemMap {
    pub(crate) fn new() -> Self {
        let version = next_ai_version();
        Self {
            map: BTreeMap::new(),
            ai_version: version,
            ai_rewrite_version: version,
            newest_entry: None,
        }
    }

    /// One item on its own appends to a conversation only when it is a whole entry (one part)
    /// newer than every entry; a part of a longer entry, a replaced part or an older entry
    /// counts as a rewrite.
    pub(crate) fn insert(&mut self, id: String, item: Item) -> Option<Item> {
        let entry = item
            .as_ai_message()
            .map(|m| (m.entry_id.clone(), m.part_count == 1));
        let old = self.map.insert(id, item);
        let replaced = old.as_ref().is_some_and(|o| o.as_ai_message().is_some());
        match entry {
            Some((entry_id, whole)) => self.added_entry(&entry_id, whole && !replaced),
            None if replaced => self.changed(true),
            None => {}
        }
        old
    }

    /// All the parts of one entry sealed on this device, so a long entry appends like a short one.
    pub(crate) fn insert_entry(
        &mut self,
        entry_id: &str,
        parts: impl IntoIterator<Item = (String, Item)>,
    ) {
        let mut replaced = false;
        for (id, item) in parts {
            if let Some(mut old) = self.map.insert(id, item) {
                replaced = true;
                old.zeroize();
            }
        }
        self.added_entry(entry_id, !replaced);
    }

    pub(crate) fn remove(&mut self, id: &str) -> Option<Item> {
        let old = self.map.remove(id);
        if old.as_ref().is_some_and(|o| o.as_ai_message().is_some()) {
            self.changed(true);
        }
        old
    }

    pub(crate) fn ai_stamp(&self) -> AiEntriesStamp {
        AiEntriesStamp {
            version: self.ai_version,
            rewrite_version: self.ai_rewrite_version,
        }
    }

    fn added_entry(&mut self, entry_id: &str, may_append: bool) {
        let newer = self.newest_entry.as_deref().is_none_or(|n| entry_id > n);
        if newer {
            self.newest_entry = Some(entry_id.to_owned());
        }
        self.changed(!(may_append && newer));
    }

    fn changed(&mut self, rewrite: bool) {
        self.ai_version = next_ai_version();
        if rewrite {
            self.ai_rewrite_version = self.ai_version;
        }
    }
}

impl Deref for ItemMap {
    type Target = BTreeMap<String, Item>;

    fn deref(&self) -> &Self::Target {
        &self.map
    }
}

impl Zeroize for ItemMap {
    fn zeroize(&mut self) {
        for item in self.map.values_mut() {
            item.zeroize();
        }
        self.map.clear();
    }
}
