use std::collections::{BTreeMap, BTreeSet, HashMap};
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
/// which maintain the conversation message index, the O(1) item counts, and the changes to AI
/// message parts that [`AiEntriesStamp`] reports.
pub(crate) struct ItemMap {
    map: BTreeMap<String, Item>,
    /// Maps each `conversation_id` to its `AiMessage` item ids in ascending item-id order.
    ai_messages: HashMap<String, BTreeSet<String>>,
    host_count: usize,
    key_count: usize,
    group_count: usize,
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
            ai_messages: HashMap::new(),
            host_count: 0,
            key_count: 0,
            group_count: 0,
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
        let old = self.map.remove(&id);
        let replaced = old.as_ref().is_some_and(|o| o.as_ai_message().is_some());
        if let Some(old) = &old {
            self.index_remove(&id, old);
        }
        self.index_add(&id, &item);
        self.map.insert(id, item);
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
            if let Some(mut old) = self.map.remove(&id) {
                replaced = true;
                self.index_remove(&id, &old);
                old.zeroize();
            }
            self.index_add(&id, &item);
            self.map.insert(id, item);
        }
        self.added_entry(entry_id, !replaced);
    }

    pub(crate) fn remove(&mut self, id: &str) -> Option<Item> {
        let old = self.map.remove(id);
        if let Some(old) = &old {
            self.index_remove(id, old);
            if old.as_ai_message().is_some() {
                self.changed(true);
            }
        }
        old
    }

    pub(crate) fn ai_message_ids(&self, conversation_id: &str) -> impl Iterator<Item = &str> + '_ {
        self.ai_messages
            .get(conversation_id)
            .into_iter()
            .flat_map(|ids| ids.iter().map(String::as_str))
    }

    pub(crate) fn ai_message_groups(&self) -> impl Iterator<Item = (&str, &BTreeSet<String>)> + '_ {
        self.ai_messages.iter().map(|(c, ids)| (c.as_str(), ids))
    }

    pub(crate) fn counts(&self) -> (usize, usize, usize) {
        (self.host_count, self.key_count, self.group_count)
    }

    pub(crate) fn ai_stamp(&self) -> AiEntriesStamp {
        AiEntriesStamp {
            version: self.ai_version,
            rewrite_version: self.ai_rewrite_version,
        }
    }

    fn index_add(&mut self, id: &str, item: &Item) {
        match item {
            Item::Host(_) | Item::TelnetHost(_) | Item::SerialHost(_) => self.host_count += 1,
            Item::Key(_) => self.key_count += 1,
            Item::Group(_) => self.group_count += 1,
            Item::AiMessage(m) => {
                self.ai_messages
                    .entry(m.conversation_id.clone())
                    .or_default()
                    .insert(id.to_owned());
            }
            _ => {}
        }
    }

    fn index_remove(&mut self, id: &str, item: &Item) {
        match item {
            Item::Host(_) | Item::TelnetHost(_) | Item::SerialHost(_) => {
                self.host_count = self.host_count.saturating_sub(1);
            }
            Item::Key(_) => self.key_count = self.key_count.saturating_sub(1),
            Item::Group(_) => self.group_count = self.group_count.saturating_sub(1),
            Item::AiMessage(m) => {
                if let Some(ids) = self.ai_messages.get_mut(&m.conversation_id) {
                    ids.remove(id);
                    if ids.is_empty() {
                        self.ai_messages.remove(&m.conversation_id);
                    }
                }
            }
            _ => {}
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
        self.ai_messages.clear();
        self.host_count = 0;
        self.key_count = 0;
        self.group_count = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AiMessage, Group, Host, SshKey, TelnetHost};

    fn msg(conv: &str, entry: &str, part: u32, part_count: u32) -> Item {
        Item::AiMessage(AiMessage {
            conversation_id: conv.into(),
            entry_id: entry.into(),
            part,
            part_count,
            data: String::new(),
            updated_at: 1,
        })
    }

    #[test]
    fn indexes_message_ids_in_order_and_tracks_counts() {
        let mut map = ItemMap::new();
        map.insert("h1".into(), Item::Host(Host::default()));
        map.insert("t1".into(), Item::TelnetHost(TelnetHost::default()));
        map.insert("k1".into(), Item::Key(SshKey::default()));
        map.insert("g1".into(), Item::Group(Group::default()));
        assert_eq!(map.counts(), (2, 1, 1));

        // Replacing an item with the same or a different type keeps counts exact.
        map.insert("h1".into(), Item::Host(Host::default()));
        assert_eq!(map.counts(), (2, 1, 1));
        map.insert("t1".into(), Item::Group(Group::default()));
        assert_eq!(map.counts(), (1, 1, 2));

        map.insert("m2".into(), msg("c1", "e1", 0, 1));
        map.insert("m1".into(), msg("c1", "e2", 0, 1));
        map.insert_entry(
            "e3",
            [
                ("m4".into(), msg("c2", "e3", 1, 2)),
                ("m3".into(), msg("c2", "e3", 0, 2)),
            ],
        );
        assert_eq!(
            map.ai_message_ids("c1").collect::<Vec<_>>(),
            vec!["m1", "m2"]
        );
        assert_eq!(
            map.ai_message_ids("c2").collect::<Vec<_>>(),
            vec!["m3", "m4"]
        );

        // Overwriting a message part with another conversation moves it cleanly.
        map.insert("m2".into(), msg("c2", "e4", 0, 1));
        assert_eq!(map.ai_message_ids("c1").collect::<Vec<_>>(), vec!["m1"]);
        assert_eq!(
            map.ai_message_ids("c2").collect::<Vec<_>>(),
            vec!["m2", "m3", "m4"]
        );

        map.remove("m1");
        assert!(map.ai_message_ids("c1").next().is_none());
        assert!(!map.ai_messages.contains_key("c1"));

        map.remove("k1");
        assert_eq!(map.counts(), (1, 0, 2));

        map.zeroize();
        assert_eq!(map.counts(), (0, 0, 0));
        assert!(map.ai_messages.is_empty());
    }
}
