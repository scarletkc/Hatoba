//! Each deletion repairs the references to the deleted item and tombstones what belongs to it, all
//! in one store transaction: a failed write leaves the database and the item map as they were, and
//! the item map changes only after the commit.

use zeroize::Zeroize;

use crate::error::{Error, Result};
use crate::model::{HostAuth, Item};
use crate::store::{ItemRow, StoreOps};
use crate::vault::{Vault, next_updated_at, seal_item, validate_item_id};

impl Vault {
    pub fn delete_host(&mut self, id: &str) -> Result<()> {
        self.live(id, Item::as_host)?;
        let puts = self
            .hosts()
            .into_iter()
            .filter(|(other_id, other)| other_id != id && other.jump_host_id.as_deref() == Some(id))
            .map(|(other_id, mut other)| {
                other.jump_host_id = None;
                (other_id, Item::Host(other))
            })
            .collect();
        let mut deletes: Vec<String> = self
            .forwards()
            .into_iter()
            .filter(|(_, forward)| forward.host_id == id)
            .map(|(forward_id, _)| forward_id)
            .collect();
        deletes.extend(
            self.ai_memories()
                .into_iter()
                .filter(|(_, memory)| memory.host_id.as_deref() == Some(id))
                .map(|(memory_id, _)| memory_id),
        );
        deletes.push(id.to_owned());
        self.commit_cascade(puts, &deletes)
    }

    pub fn delete_telnet_host(&mut self, id: &str) -> Result<()> {
        self.live(id, Item::as_telnet_host)?;
        self.delete_with_memories(id)
    }

    pub fn delete_serial_host(&mut self, id: &str) -> Result<()> {
        self.live(id, Item::as_serial_host)?;
        self.delete_with_memories(id)
    }

    fn delete_with_memories(&mut self, id: &str) -> Result<()> {
        let mut deletes: Vec<String> = self
            .ai_memories()
            .into_iter()
            .filter(|(_, memory)| memory.host_id.as_deref() == Some(id))
            .map(|(memory_id, _)| memory_id)
            .collect();
        deletes.push(id.to_owned());
        self.commit_cascade(Vec::new(), &deletes)
    }

    pub fn delete_group(&mut self, id: &str) -> Result<()> {
        self.live(id, Item::as_group)?;
        let hosts = out_of_group(self.hosts(), id, |host| &mut host.group_id, Item::Host);
        let telnet_hosts = out_of_group(
            self.telnet_hosts(),
            id,
            |host| &mut host.group_id,
            Item::TelnetHost,
        );
        let serial_hosts = out_of_group(
            self.serial_hosts(),
            id,
            |host| &mut host.group_id,
            Item::SerialHost,
        );
        let children = self
            .groups()
            .into_iter()
            .filter(|(child_id, child)| child_id != id && child.parent_id.as_deref() == Some(id))
            .map(|(child_id, mut child)| {
                child.parent_id = None;
                (child_id, Item::Group(child))
            });
        let puts = hosts
            .chain(telnet_hosts)
            .chain(serial_hosts)
            .chain(children)
            .collect();
        self.commit_cascade(puts, &[id.to_owned()])
    }

    pub fn delete_key(&mut self, id: &str) -> Result<()> {
        self.live(id, Item::as_key)?;
        let puts = self
            .hosts()
            .into_iter()
            .filter(|(_, host)| matches!(&host.auth, HostAuth::Key { key_id } if key_id == id))
            .map(|(host_id, mut host)| {
                host.auth = HostAuth::Ask;
                (host_id, Item::Host(host))
            })
            .collect();
        self.commit_cascade(puts, &[id.to_owned()])
    }

    pub(crate) fn live<T>(&self, id: &str, pick: impl Fn(&Item) -> Option<&T>) -> Result<()> {
        if !self.is_unlocked() {
            return Err(Error::Locked);
        }
        self.get(id)
            .and_then(pick)
            .map(|_| ())
            .ok_or_else(|| Error::ItemNotFound(id.to_owned()))
    }

    /// Writes every `(id, item)` pair in one store transaction, updating the in-memory item map
    /// only after commit so a failure leaves the vault untouched.
    pub fn put_batch(&mut self, puts: Vec<(String, Item)>) -> Result<()> {
        for (id, item) in &puts {
            validate_item_id(id, item)?;
        }
        if puts.is_empty() {
            return Ok(());
        }
        self.commit_cascade(puts, &[])
    }

    pub(crate) fn commit_cascade(
        &mut self,
        puts: Vec<(String, Item)>,
        deletes: &[String],
    ) -> Result<()> {
        self.commit(puts, deletes, false)
    }

    /// One of `deletes` that is gone already fails the commit, unless `skip_gone`.
    pub(crate) fn commit(
        &mut self,
        mut puts: Vec<(String, Item)>,
        deletes: &[String],
        skip_gone: bool,
    ) -> Result<()> {
        let now = self.clock.now_ms();
        let Self {
            store, unlocked, ..
        } = self;
        let unlocked = unlocked.as_mut().ok_or(Error::Locked)?;
        let vault_key = &unlocked.vault_key;
        store.transaction(|tx| {
            for (id, item) in &mut puts {
                let previous = tx.item_row(id)?;
                let updated_at = next_updated_at(previous.as_ref(), now);
                item.set_updated_at(updated_at);
                let envelope = seal_item(vault_key, id, item)?;
                let revision = previous.map_or(0, |p| p.revision);
                tx.upsert_item_row(&ItemRow::live(
                    id.clone(),
                    envelope.to_json(),
                    revision,
                    updated_at,
                ))?;
            }
            for id in deletes {
                let Some(row) = tx.item_row(id)?.filter(|r| !r.deleted) else {
                    if skip_gone {
                        continue;
                    }
                    return Err(Error::ItemNotFound(id.clone()));
                };
                tx.upsert_item_row(&ItemRow::tombstone(
                    id.clone(),
                    row.revision,
                    next_updated_at(Some(&row), now),
                ))?;
            }
            Ok(())
        })?;
        for (id, mut item) in puts {
            item.strip_message_data();
            if let Some(mut old) = unlocked.items.insert(id, item) {
                old.zeroize();
            }
        }
        for id in deletes {
            if let Some(mut item) = unlocked.items.remove(id) {
                item.zeroize();
            }
        }
        Ok(())
    }
}

/// The items of `list` that are in group `group`, taken out of it.
fn out_of_group<'a, T>(
    list: Vec<(String, T)>,
    group: &'a str,
    group_id: fn(&mut T) -> &mut Option<String>,
    item: fn(T) -> Item,
) -> impl Iterator<Item = (String, Item)> + 'a
where
    T: 'a,
{
    list.into_iter().filter_map(move |(id, mut member)| {
        let member_group = group_id(&mut member);
        if member_group.as_deref() != Some(group) {
            return None;
        }
        *member_group = None;
        Some((id, item(member)))
    })
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;

    use super::*;
    use crate::model::{AiMemory, Group, PortForward, SerialHost, TelnetHost};
    use crate::test_support::{
        TEST_PASSWORD as PW, host_item_with as host, key_item, unlocked_vault_at,
    };
    use crate::vault::ManualClock;

    fn vault() -> (Vault, Arc<ManualClock>) {
        let (v, clock, _) = unlocked_vault_at(1_000_000, PW);
        (v, clock)
    }

    fn group(name: &str, parent_id: Option<&str>) -> Item {
        Item::Group(Group {
            name: name.into(),
            parent_id: parent_id.map(str::to_owned),
            ..Group::default()
        })
    }

    fn forward(host_id: &str, port: u16) -> Item {
        Item::Forward(PortForward {
            host_id: host_id.into(),
            bind_address: "127.0.0.1".into(),
            bind_port: port,
            dest_host: Some("localhost".into()),
            dest_port: Some(port),
            ..PortForward::default()
        })
    }

    fn memory(host_id: Option<&str>) -> Item {
        Item::AiMemory(AiMemory {
            name: "sudo".into(),
            content: "Uses doas.".into(),
            host_id: host_id.map(str::to_owned),
            ..AiMemory::default()
        })
    }

    fn key(name: &str) -> Item {
        key_item(name, "PRIVATE-KEY-BODY")
    }

    fn rows(vault: &Vault) -> BTreeMap<String, ItemRow> {
        vault
            .store
            .item_rows()
            .unwrap()
            .into_iter()
            .map(|row| (row.id.clone(), row))
            .collect()
    }

    fn items(vault: &Vault) -> BTreeMap<String, Item> {
        vault
            .items()
            .map(|(id, item)| (id.to_owned(), item.clone()))
            .collect()
    }

    fn settle(vault: &Vault) {
        vault
            .store
            .conn()
            .execute_batch("UPDATE items SET dirty = 0, revision = 7")
            .unwrap();
    }

    fn changed(
        before: &BTreeMap<String, ItemRow>,
        after: &BTreeMap<String, ItemRow>,
    ) -> BTreeSet<String> {
        after
            .iter()
            .filter(|(id, row)| before.get(*id) != Some(*row))
            .map(|(id, _)| id.clone())
            .collect()
    }

    fn fail_writes_of(vault: &Vault, id: &str) {
        vault
            .store
            .conn()
            .execute_batch(&format!(
                "CREATE TEMP TRIGGER fail_insert BEFORE INSERT ON items WHEN NEW.id = '{id}' \
                   BEGIN SELECT RAISE(ABORT, 'injected'); END; \
                 CREATE TEMP TRIGGER fail_update BEFORE UPDATE ON items WHEN NEW.id = '{id}' \
                   BEGIN SELECT RAISE(ABORT, 'injected'); END;"
            ))
            .unwrap();
    }

    /// Makes the commit fail: every write leaves a deferred foreign key broken.
    fn fail_commit(vault: &Vault) {
        vault
            .store
            .conn()
            .execute_batch(
                "CREATE TEMP TABLE parent (id INTEGER PRIMARY KEY); \
                 CREATE TEMP TABLE child \
                   (parent_id INTEGER REFERENCES parent(id) DEFERRABLE INITIALLY DEFERRED); \
                 CREATE TEMP TRIGGER fail_insert AFTER INSERT ON items \
                   BEGIN INSERT INTO child VALUES (1); END; \
                 CREATE TEMP TRIGGER fail_update AFTER UPDATE ON items \
                   BEGIN INSERT INTO child VALUES (1); END;",
            )
            .unwrap();
    }

    fn heal(vault: &Vault) {
        vault
            .store
            .conn()
            .execute_batch(
                "DROP TRIGGER temp.fail_insert; DROP TRIGGER temp.fail_update; \
                 DROP TABLE IF EXISTS temp.child; DROP TABLE IF EXISTS temp.parent;",
            )
            .unwrap();
    }

    fn assert_atomic(vault: &mut Vault, written: &[&str], op: impl Fn(&mut Vault) -> Result<()>) {
        let (rows_before, items_before) = (rows(vault), items(vault));
        for id in written {
            fail_writes_of(vault, id);
            assert!(
                op(vault).is_err(),
                "a failed write of {id} fails the deletion"
            );
            heal(vault);
            assert_eq!(
                rows(vault),
                rows_before,
                "no row changed after a failed write of {id}"
            );
            assert_eq!(
                items(vault),
                items_before,
                "no item changed after a failed write of {id}"
            );
        }
        fail_commit(vault);
        assert!(op(vault).is_err(), "a failed commit fails the deletion");
        heal(vault);
        assert_eq!(
            rows(vault),
            rows_before,
            "no row changed after a failed commit"
        );
        assert_eq!(
            items(vault),
            items_before,
            "no item changed after a failed commit"
        );
    }

    #[test]
    fn deleting_a_host_clears_jumps_to_it_and_deletes_its_forwards_and_memories() {
        let (mut v, clock) = vault();
        let gone = v.put(None, host("bastion", |_| {})).unwrap();
        let through = v
            .put(None, host("inner", |h| h.jump_host_id = Some(gone.clone())))
            .unwrap();
        let other = v.put(None, host("other", |_| {})).unwrap();
        let its_forward = v.put(None, forward(&gone, 8080)).unwrap();
        let other_forward = v.put(None, forward(&other, 9090)).unwrap();
        let its_memory = v.put(None, memory(Some(&gone))).unwrap();
        let other_memory = v.put(None, memory(Some(&other))).unwrap();
        let global_memory = v.put(None, memory(None)).unwrap();
        settle(&v);
        clock.advance(1_000);

        assert_atomic(&mut v, &[&through, &its_forward, &its_memory, &gone], |v| {
            v.delete_host(&gone)
        });
        let before = rows(&v);
        v.delete_host(&gone).unwrap();
        let after = rows(&v);

        assert_eq!(
            changed(&before, &after),
            BTreeSet::from([
                gone.clone(),
                through.clone(),
                its_forward.clone(),
                its_memory.clone()
            ])
        );
        for id in [&gone, &its_forward, &its_memory] {
            let row = &after[id];
            assert!(row.deleted && row.envelope.is_none() && row.dirty && row.revision == 7);
            assert!(row.updated_at > before[id].updated_at);
            assert!(v.get(id).is_none());
        }
        let row = &after[&through];
        assert!(!row.deleted && row.dirty && row.revision == 7);
        assert_eq!(row.updated_at, 1_001_000);
        let inner = v.get(&through).and_then(Item::as_host).unwrap();
        assert_eq!(inner.jump_host_id, None);
        assert_eq!(inner.updated_at, 1_001_000);
        assert!(v.get(&other).is_some() && v.get(&other_forward).is_some());
        assert!(v.get(&other_memory).is_some() && v.get(&global_memory).is_some());

        let items_after = items(&v);
        v.lock();
        v.unlock(PW).unwrap();
        assert_eq!(items(&v), items_after);
    }

    #[test]
    fn deleting_a_group_moves_its_telnet_and_serial_hosts_to_the_top() {
        let (mut v, _clock) = vault();
        let gone = v.put(None, group("switches", None)).unwrap();
        let switch = v
            .put(
                None,
                Item::TelnetHost(TelnetHost {
                    name: "core".into(),
                    address: "10.0.0.2".into(),
                    group_id: Some(gone.clone()),
                    ..TelnetHost::default()
                }),
            )
            .unwrap();
        let console = v
            .put(
                None,
                Item::SerialHost(SerialHost {
                    group_id: Some(gone.clone()),
                    ..SerialHost::default()
                }),
            )
            .unwrap();
        v.delete_group(&gone).unwrap();
        let moved = v.get(&switch).and_then(Item::as_telnet_host).unwrap();
        assert_eq!(moved.group_id, None);
        let moved = v.get(&console).and_then(Item::as_serial_host).unwrap();
        assert_eq!(moved.group_id, None);
    }

    #[test]
    fn deleting_a_serial_host_deletes_its_memories_and_its_port() {
        let (mut v, _clock) = vault();
        let console = v
            .put(None, Item::SerialHost(SerialHost::default()))
            .unwrap();
        v.set_serial_port(&console, Some("COM3")).unwrap();
        assert_eq!(v.local_state(&console).serial_port.as_deref(), Some("COM3"));
        let memory = v
            .put(
                None,
                Item::AiMemory(AiMemory {
                    name: "boot".into(),
                    host_id: Some(console.clone()),
                    ..AiMemory::default()
                }),
            )
            .unwrap();
        assert!(matches!(
            v.delete_telnet_host(&console),
            Err(Error::ItemNotFound(_))
        ));
        v.delete_serial_host(&console).unwrap();
        assert!(v.get(&console).is_none() && v.get(&memory).is_none());
        assert_eq!(v.local_state(&console).serial_port, None);
    }

    #[test]
    fn deleting_a_telnet_host_deletes_its_memories() {
        let (mut v, _clock) = vault();
        let switch = v
            .put(
                None,
                Item::TelnetHost(TelnetHost {
                    address: "10.0.0.2".into(),
                    ..TelnetHost::default()
                }),
            )
            .unwrap();
        let memory = v
            .put(
                None,
                Item::AiMemory(AiMemory {
                    name: "vlans".into(),
                    host_id: Some(switch.clone()),
                    ..AiMemory::default()
                }),
            )
            .unwrap();
        assert!(matches!(
            v.delete_host(&switch),
            Err(Error::ItemNotFound(_))
        ));
        v.delete_telnet_host(&switch).unwrap();
        assert!(v.get(&switch).is_none() && v.get(&memory).is_none());
    }

    #[test]
    fn deleting_a_group_moves_its_hosts_and_children_to_the_top() {
        let (mut v, clock) = vault();
        let gone = v.put(None, group("prod", None)).unwrap();
        let child = v.put(None, group("prod-eu", Some(&gone))).unwrap();
        let sibling = v.put(None, group("staging", None)).unwrap();
        let member = v
            .put(None, host("api", |h| h.group_id = Some(gone.clone())))
            .unwrap();
        let in_child = v
            .put(None, host("eu-api", |h| h.group_id = Some(child.clone())))
            .unwrap();
        settle(&v);
        clock.advance(1_000);

        assert_atomic(&mut v, &[&member, &child, &gone], |v| v.delete_group(&gone));
        let before = rows(&v);
        v.delete_group(&gone).unwrap();
        let after = rows(&v);

        assert_eq!(
            changed(&before, &after),
            BTreeSet::from([gone.clone(), child.clone(), member.clone()])
        );
        assert!(after[&gone].deleted && v.get(&gone).is_none());
        assert!(after[&child].dirty && after[&member].dirty);
        let Some(Item::Group(child_group)) = v.get(&child) else {
            panic!("the child group stays")
        };
        assert_eq!(child_group.parent_id, None);
        let member_host = v.get(&member).and_then(Item::as_host).unwrap();
        assert_eq!(member_host.group_id, None);
        let eu_host = v.get(&in_child).and_then(Item::as_host).unwrap();
        assert_eq!(eu_host.group_id.as_deref(), Some(child.as_str()));
        assert!(v.get(&sibling).is_some());

        let items_after = items(&v);
        v.lock();
        v.unlock(PW).unwrap();
        assert_eq!(items(&v), items_after);
    }

    #[test]
    fn deleting_a_key_makes_its_hosts_ask() {
        let (mut v, clock) = vault();
        let gone = v.put(None, key("deploy")).unwrap();
        let kept = v.put(None, key("backup")).unwrap();
        let signed_in = v
            .put(
                None,
                host("web", |h| {
                    h.auth = HostAuth::Key {
                        key_id: gone.clone(),
                    };
                }),
            )
            .unwrap();
        let other_key = v
            .put(
                None,
                host("db", |h| {
                    h.auth = HostAuth::Key {
                        key_id: kept.clone(),
                    };
                }),
            )
            .unwrap();
        let password = v
            .put(None, host("cache", |h| h.auth = HostAuth::password("pw")))
            .unwrap();
        settle(&v);
        clock.advance(1_000);

        assert_atomic(&mut v, &[&signed_in, &gone], |v| v.delete_key(&gone));
        let before = rows(&v);
        v.delete_key(&gone).unwrap();
        let after = rows(&v);

        assert_eq!(
            changed(&before, &after),
            BTreeSet::from([gone.clone(), signed_in.clone()])
        );
        assert!(after[&gone].deleted && v.get(&gone).is_none());
        let auth = |id: &str| v.get(id).and_then(Item::as_host).unwrap().auth.clone();
        assert_eq!(auth(&signed_in), HostAuth::Ask);
        assert_eq!(auth(&other_key), HostAuth::Key { key_id: kept });
        assert_eq!(auth(&password), HostAuth::password("pw"));

        let items_after = items(&v);
        v.lock();
        v.unlock(PW).unwrap();
        assert_eq!(items(&v), items_after);
    }

    #[test]
    fn a_missing_or_other_item_or_a_locked_vault_is_refused() {
        let (mut v, _clock) = vault();
        let host_id = v.put(None, host("web", |_| {})).unwrap();
        let group_id = v.put(None, group("prod", None)).unwrap();
        let before = rows(&v);

        assert!(matches!(
            v.delete_host(&group_id),
            Err(Error::ItemNotFound(_))
        ));
        assert!(matches!(
            v.delete_group(&host_id),
            Err(Error::ItemNotFound(_))
        ));
        assert!(matches!(
            v.delete_key(&host_id),
            Err(Error::ItemNotFound(_))
        ));
        assert!(matches!(
            v.delete_host("missing"),
            Err(Error::ItemNotFound(_))
        ));
        v.delete_host(&host_id).unwrap();
        assert!(matches!(
            v.delete_host(&host_id),
            Err(Error::ItemNotFound(_))
        ));
        assert_eq!(changed(&before, &rows(&v)), BTreeSet::from([host_id]));

        v.lock();
        assert!(matches!(v.delete_group(&group_id), Err(Error::Locked)));
    }
}
