//! Each host and Telnet host has a place, its `sort`: the order goes by place, and the hosts
//! without one (0) come after the others. Places leave room between them, so moving some hosts
//! writes only those and adding a host writes only it; where two neighbours leave no room, every
//! host is numbered again.

use std::collections::HashSet;

use crate::error::{Error, Result};
use crate::model::Item;
use crate::vault::Vault;

pub const PLACE_STEP: i64 = 1 << 16;

/// The places of a longest run that already rises stay as they are, and the others are spread out
/// between them.
#[must_use]
pub fn arrange(places: &[i64]) -> Vec<i64> {
    let keep = rising(places);
    let mut out = places.to_vec();
    let mut before = 0i128;
    let mut i = 0;
    while i < places.len() {
        if keep[i] {
            before = i128::from(places[i]);
            i += 1;
            continue;
        }
        let start = i;
        while i < places.len() && !keep[i] {
            i += 1;
        }
        let count = (i - start) as i128;
        let after = places
            .get(i)
            .map_or(before + i128::from(PLACE_STEP) * (count + 1), |&p| {
                i128::from(p)
            });
        if after - before <= count {
            return numbered(places.len());
        }
        for (k, slot) in out[start..i].iter_mut().enumerate() {
            let place = before + (after - before) * (k as i128 + 1) / (count + 1);
            match i64::try_from(place) {
                Ok(place) => *slot = place,
                Err(_) => return numbered(places.len()),
            }
        }
    }
    out
}

fn numbered(n: usize) -> Vec<i64> {
    (1..=n as i64).map(|i| i * PLACE_STEP).collect()
}

fn rising(places: &[i64]) -> Vec<bool> {
    // `tails[n]`: the item that ends the run of length n + 1 with the lowest last place so far.
    let mut tails: Vec<usize> = Vec::new();
    let mut prev: Vec<Option<usize>> = vec![None; places.len()];
    for (i, &place) in places.iter().enumerate() {
        if place <= 0 {
            continue;
        }
        let at = tails.partition_point(|&t| places[t] < place);
        prev[i] = at.checked_sub(1).map(|a| tails[a]);
        if at == tails.len() {
            tails.push(i);
        } else {
            tails[at] = i;
        }
    }
    let mut keep = vec![false; places.len()];
    let mut next = tails.last().copied();
    while let Some(i) = next {
        keep[i] = true;
        next = prev[i];
    }
    keep
}

fn place_of(item: &Item) -> Option<i64> {
    match item {
        Item::Host(host) => Some(host.sort),
        Item::TelnetHost(host) => Some(host.sort),
        _ => None,
    }
}

fn set_place(item: &mut Item, place: i64) {
    match item {
        Item::Host(host) => host.sort = place,
        Item::TelnetHost(host) => host.sort = place,
        _ => {}
    }
}

/// `(new_places, renumbered_existing_puts)` returned by [`Vault::allocate_host_places`].
pub type AllocatedHostPlaces = (Vec<i64>, Vec<(String, Item)>);

impl Vault {
    /// Writes as few of them as it can, in one transaction. Ids that name neither are skipped, and
    /// the hosts `order` leaves out keep their places.
    pub fn arrange_hosts(&mut self, order: &[String]) -> Result<()> {
        if !self.is_unlocked() {
            return Err(Error::Locked);
        }
        let mut seen: HashSet<&str> = HashSet::with_capacity(order.len());
        let mut ids: Vec<String> = Vec::with_capacity(order.len());
        let mut places = Vec::with_capacity(order.len());
        for id in order {
            if let Some(place) = self.get(id).and_then(place_of)
                && seen.insert(id.as_str())
            {
                ids.push(id.clone());
                places.push(place);
            }
        }
        self.write_places(&ids, &places, &arrange(&places))
    }

    /// Allocates `count` consecutive places at the end of the custom order (or `0` for all when
    /// no host has a custom place yet), returning `(new_places, renumbered_existing_puts)` without
    /// writing anything so callers can commit everything in one batch transaction.
    pub fn allocate_host_places(&self, count: usize) -> Result<AllocatedHostPlaces> {
        if !self.is_unlocked() {
            return Err(Error::Locked);
        }
        if count == 0 {
            return Ok((Vec::new(), Vec::new()));
        }
        let max_place = self
            .items()
            .filter_map(|(_, item)| place_of(item))
            .filter(|&place| place > 0)
            .max();
        let Some(max_place) = max_place else {
            return Ok((vec![0; count], Vec::new()));
        };
        let step = i128::from(PLACE_STEP);
        if i128::from(max_place) + step * (count as i128) <= i128::from(i64::MAX) {
            let places = (1..=count as i64)
                .map(|k| max_place + k * PLACE_STEP)
                .collect();
            return Ok((places, Vec::new()));
        }
        // Not enough room past `max_place`: renumber existing placed hosts and place the new ones
        // after them.
        let mut placed: Vec<(String, i64)> = self
            .items()
            .filter_map(|(id, item)| place_of(item).map(|place| (id.to_owned(), place)))
            .filter(|(_, place)| *place > 0)
            .collect();
        placed.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        let total = placed.len() + count;
        let all = numbered(total);
        let mut puts = Vec::new();
        for ((id, old), &new) in placed.iter().zip(&all) {
            if *old == new {
                continue;
            }
            if let Some(mut item) = self.get(id).cloned() {
                set_place(&mut item, new);
                puts.push((id.clone(), item));
            }
        }
        Ok((all[placed.len()..].to_vec(), puts))
    }

    /// Right after the host `after` or else at the end of the custom order; other hosts move along
    /// where there is no room. 0 while no host has a place, as the custom order has not been made
    /// yet, and after a host without one, so the copy stays beside it among the hosts ordered by
    /// name.
    pub fn place_new_host(&mut self, after: Option<&str>) -> Result<i64> {
        if !self.is_unlocked() {
            return Err(Error::Locked);
        }
        if let Some(after) = after
            && self.get(after).and_then(place_of) == Some(0)
        {
            return Ok(0);
        }
        let mut placed: Vec<(String, i64)> = self
            .items()
            .filter_map(|(id, item)| place_of(item).map(|place| (id.to_owned(), place)))
            .filter(|(_, place)| *place > 0)
            .collect();
        if placed.is_empty() {
            return Ok(0);
        }
        placed.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        let at = after
            .and_then(|after| placed.iter().position(|(id, _)| id == after))
            .map_or(placed.len(), |i| i + 1);
        placed.insert(at, (String::new(), 0));
        let (ids, places): (Vec<String>, Vec<i64>) = placed.into_iter().unzip();
        let arranged = arrange(&places);
        self.write_places(&ids, &places, &arranged)?;
        Ok(arranged[at])
    }

    /// Skips the empty id that stands for a host not saved yet.
    fn write_places(&mut self, ids: &[String], places: &[i64], arranged: &[i64]) -> Result<()> {
        let mut puts = Vec::new();
        for ((id, &old), &new) in ids.iter().zip(places).zip(arranged) {
            if old == new || id.is_empty() {
                continue;
            }
            if let Some(mut item) = self.get(id).cloned() {
                set_place(&mut item, new);
                puts.push((id.clone(), item));
            }
        }
        if puts.is_empty() {
            return Ok(());
        }
        self.commit_cascade(puts, &[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::TelnetHost;
    use crate::test_support::{host_item_with, unlocked_vault as vault};

    const STEP: i64 = PLACE_STEP;

    #[test]
    fn a_rising_order_stays_as_it_is() {
        assert_eq!(arrange(&[1, 5, 9]), vec![1, 5, 9]);
        assert_eq!(arrange(&[]), Vec::<i64>::new());
    }

    #[test]
    fn hosts_without_places_are_numbered() {
        assert_eq!(arrange(&[0, 0, 0]), vec![STEP, 2 * STEP, 3 * STEP]);
    }

    #[test]
    fn a_moved_host_alone_gets_a_new_place() {
        assert_eq!(
            arrange(&[3 * STEP, STEP, 2 * STEP, 4 * STEP]),
            vec![STEP / 2, STEP, 2 * STEP, 4 * STEP]
        );
        assert_eq!(
            arrange(&[STEP, 3 * STEP, 4 * STEP, 2 * STEP]),
            vec![STEP, 3 * STEP, 4 * STEP, 5 * STEP]
        );
    }

    #[test]
    fn hosts_moved_together_are_spread_between_their_neighbours() {
        assert_eq!(
            arrange(&[STEP, 0, 0, 4 * STEP]),
            vec![STEP, 2 * STEP, 3 * STEP, 4 * STEP]
        );
    }

    #[test]
    fn hosts_without_places_go_after_the_last_place() {
        assert_eq!(arrange(&[7, 0, 0]), vec![7, 7 + STEP, 7 + 2 * STEP]);
    }

    #[test]
    fn neighbours_without_room_number_every_host_again() {
        assert_eq!(arrange(&[1, 3, 2]), vec![STEP, 2 * STEP, 3 * STEP]);
        assert_eq!(arrange(&[0, 1]), vec![STEP, 2 * STEP]);
        assert_eq!(arrange(&[i64::MAX, 0]), vec![STEP, 2 * STEP]);
    }

    fn add(vault: &mut Vault, name: &str, sort: i64) -> String {
        vault
            .put(None, host_item_with(name, |h| h.sort = sort))
            .unwrap()
    }

    fn place(vault: &Vault, id: &str) -> i64 {
        vault.get(id).and_then(place_of).unwrap()
    }

    #[test]
    fn arranging_writes_only_the_hosts_that_move() {
        let (mut vault, clock) = vault();
        let a = add(&mut vault, "a", STEP);
        let b = add(&mut vault, "b", 2 * STEP);
        let c = add(&mut vault, "c", 3 * STEP);
        let t = vault
            .put(
                None,
                Item::TelnetHost(TelnetHost {
                    name: "switch".into(),
                    sort: 4 * STEP,
                    ..TelnetHost::default()
                }),
            )
            .unwrap();
        let written = |v: &Vault, id: &str| v.get(id).unwrap().updated_at();
        let before = written(&vault, &a);
        clock.advance(1_000);

        vault
            .arrange_hosts(&[t.clone(), a.clone(), "missing".into(), b.clone(), c.clone()])
            .unwrap();

        assert_eq!(place(&vault, &t), STEP / 2);
        assert_eq!(place(&vault, &a), STEP);
        assert_eq!(written(&vault, &a), before);
        assert!(written(&vault, &t) > before);
    }

    #[test]
    fn a_locked_vault_has_no_order_to_change() {
        let (mut vault, _) = vault();
        vault.lock();
        assert!(matches!(vault.arrange_hosts(&[]), Err(Error::Locked)));
        assert!(matches!(vault.place_new_host(None), Err(Error::Locked)));
    }

    #[test]
    fn a_new_host_has_no_place_until_the_order_is_made() {
        let (mut vault, _) = vault();
        add(&mut vault, "a", 0);
        assert_eq!(vault.place_new_host(None).unwrap(), 0);
    }

    #[test]
    fn a_new_host_goes_last_or_after_the_one_it_copies() {
        let (mut vault, _) = vault();
        let a = add(&mut vault, "a", STEP);
        let b = add(&mut vault, "b", STEP + 1);
        let legacy = add(&mut vault, "legacy", 0);
        assert_eq!(vault.place_new_host(None).unwrap(), STEP + 1 + STEP);
        assert_eq!(vault.place_new_host(Some(&legacy)).unwrap(), 0);
        assert_eq!(vault.place_new_host(Some(&a)).unwrap(), 2 * STEP);
        assert_eq!(place(&vault, &a), STEP);
        assert_eq!(place(&vault, &b), 3 * STEP);
    }

    #[test]
    fn allocate_host_places_batches_new_hosts_and_handles_overflow() {
        let (mut vault, _) = vault();
        let a = add(&mut vault, "a", 0);
        assert_eq!(
            vault.allocate_host_places(3).unwrap(),
            (vec![0, 0, 0], vec![])
        );

        vault.arrange_hosts(&[a.clone(), a.clone()]).unwrap();
        assert_eq!(place(&vault, &a), STEP);

        let (places, renumbered) = vault.allocate_host_places(3).unwrap();
        assert_eq!(places, [2 * STEP, 3 * STEP, 4 * STEP]);
        assert!(renumbered.is_empty());

        let high = add(&mut vault, "high", i64::MAX - STEP / 2);
        let (places, renumbered) = vault.allocate_host_places(2).unwrap();
        assert_eq!(places, [3 * STEP, 4 * STEP]);
        assert_eq!(renumbered.len(), 1);
        assert_eq!(renumbered[0].0, high);
        assert_eq!(place_of(&renumbered[0].1), Some(2 * STEP));
    }
}
