//! Random sequences of edits, deletions, syncs and lost answers on two devices, run on the real
//! engine, vault and store. However a sequence goes, once both devices have synced:
//!
//! - they hold the same items, and nothing is left to push;
//! - no item is back at a version that an edit or a deletion had already replaced;
//! - a version that lost to one made without knowing it is in a conflict log, and a key's is kept
//!   as a conflict copy too (§6.4).
//!
//! The seed is fixed, so that a pull request fails only for what it changed. The development guide
//! says how to try other sequences.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Waker};

use proptest::prelude::*;
use proptest::test_runner::{RngSeed, TestCaseResult};

use super::*;

/// The items a sequence works on: the first two exist on both devices from the start, and the
/// others are added by the first write to them. Odd ones are keys.
const SLOTS: usize = 4;

#[derive(Clone, Copy, Debug)]
struct Write {
    slot: usize,
    delete: bool,
    /// How far this device's clock moves first. The two clocks move apart, and can also tie.
    wait: i64,
}

#[derive(Clone, Copy, Debug)]
enum Op {
    Write(usize, Write),
    Sync {
        dev: usize,
        /// The other device syncs between this one's pull and its push.
        other_syncs: bool,
        /// Written on this device while its push is in flight.
        during_push: Option<Write>,
        /// The server applies the push, but its answer never arrives.
        lose_answer: bool,
    },
    /// Disconnects the device, or joins the same remote again.
    Connection(usize),
}

fn write() -> impl Strategy<Value = Write> {
    (0..SLOTS, prop::bool::weighted(0.3), 0..3_i64).prop_map(|(slot, delete, wait)| Write {
        slot,
        delete,
        wait,
    })
}

fn op() -> impl Strategy<Value = Op> {
    let sync = (
        0..2_usize,
        prop::bool::weighted(0.2),
        prop::option::weighted(0.2, write()),
        prop::bool::weighted(0.3),
    );
    prop_oneof![
        5 => (0..2_usize, write()).prop_map(|(dev, write)| Op::Write(dev, write)),
        5 => sync.prop_map(|(dev, other_syncs, during_push, lose_answer)| Op::Sync {
            dev,
            other_syncs,
            during_push,
            lose_answer,
        }),
        1 => (0..2_usize).prop_map(Op::Connection),
    ]
}

/// One edit or deletion. A live version's index is in its item's name, so what a device holds
/// says which version it is.
struct Version {
    slot: usize,
    deleted: bool,
    /// The versions this one replaced, directly or not.
    replaced: BTreeSet<usize>,
}

#[derive(Default)]
struct History {
    ids: [Option<String>; SLOTS],
    versions: Vec<Version>,
    /// Versions each device pushed without getting the answer, until its next round.
    unanswered: [BTreeSet<usize>; 2],
    /// Versions that came back in the one way §6.4 leaves open ([`Run::note_returns`]), each with
    /// how many versions had been made before that round: only those may be undone by it.
    returned: BTreeMap<usize, usize>,
}

struct Run {
    /// For setting sync up, which derives keys on a blocking thread.
    runtime: tokio::runtime::Runtime,
    server: Arc<FakeServer>,
    devs: [Dev; 2],
    connected: [AtomicBool; 2],
    history: Mutex<History>,
}

/// The fake server answers at once, so nothing here waits. That lets one device sync inside a hook
/// that runs while the other's round is under way.
fn now<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("the fake server made a round wait"),
    }
}

fn version_name(version: usize) -> String {
    format!("v{version}")
}

fn version_of(item: &Item) -> Option<usize> {
    item.display_name().strip_prefix('v')?.parse().ok()
}

impl Run {
    fn new() -> Arc<Self> {
        let server = FakeServer::new();
        let clocks = [T0, T0 + 1].map(|at| Arc::new(ManualClock::new(at)));
        let run = Arc::new(Self {
            devs: [
                device(&server, &clocks[0], "device-a", true),
                device(&server, &clocks[1], "device-b", false),
            ],
            runtime: tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
            server,
            connected: [AtomicBool::new(true), AtomicBool::new(true)],
            history: Mutex::default(),
        });
        for slot in 0..2 {
            run.write(
                0,
                Write {
                    slot,
                    delete: false,
                    wait: 0,
                },
            );
        }
        run.runtime.block_on(async {
            enable(&run.devs[0]).await;
            restore(&run.devs[1]).await;
        });
        run.server.set_pull_page_cap(1);
        run
    }

    fn connected(&self, dev: usize) -> bool {
        self.connected[dev].load(Ordering::Relaxed)
    }

    fn apply(self: &Arc<Self>, op: Op) {
        match op {
            Op::Write(dev, write) => self.write(dev, write),
            Op::Sync {
                dev,
                other_syncs,
                during_push,
                lose_answer,
            } => {
                if !self.connected(dev) {
                    return;
                }
                if other_syncs {
                    let run = Arc::clone(self);
                    self.devs[dev].backend.on_next_pull(move || {
                        run.server.answer_pushes();
                        run.sync(1 - dev);
                        if lose_answer {
                            run.server.lose_next_push_response();
                        }
                    });
                }
                if let Some(write) = during_push {
                    let run = Arc::clone(self);
                    let written = AtomicBool::new(false);
                    self.devs[dev].backend.on_push(move || {
                        if !written.swap(true, Ordering::Relaxed) {
                            run.write(dev, write);
                        }
                    });
                }
                if lose_answer {
                    self.sync_losing_the_answer(dev);
                } else {
                    self.sync(dev);
                }
                self.devs[dev].backend.clear_push_hook();
            }
            Op::Connection(dev) => {
                if self.connected(dev) {
                    self.devs[dev].v().set_sync_config(None).unwrap();
                    self.connected[dev].store(false, Ordering::Relaxed);
                } else {
                    self.rejoin(dev);
                }
            }
        }
    }

    /// Edits, deletes or adds the item, or does nothing when this device doesn't hold it.
    fn write(&self, dev: usize, write: Write) {
        let mut history = self.history.lock().unwrap();
        let device = &self.devs[dev];
        let slot = write.slot;
        let version = history.versions.len();
        let mut replaced = BTreeSet::new();
        device.clock.advance(write.wait);
        if let Some(id) = history.ids[slot].clone() {
            let Some(held) = device.v().get(&id).and_then(version_of) else {
                return;
            };
            replaced.clone_from(&history.versions[held].replaced);
            replaced.insert(held);
            if write.delete {
                device.v().delete(&id).unwrap();
            } else {
                device.rename(&id, &version_name(version));
            }
        } else if write.delete {
            return;
        } else {
            let name = version_name(version);
            let item = if slot % 2 == 1 {
                key(&name, "PRIVATE-KEY-BODY")
            } else {
                host(&name)
            };
            history.ids[slot] = Some(device.put(item));
        }
        history.versions.push(Version {
            slot,
            deleted: write.delete,
            replaced,
        });
    }

    fn sync(&self, dev: usize) {
        if self.connected(dev) {
            self.round(dev).unwrap();
        }
    }

    fn round(&self, dev: usize) -> Result<SyncReport> {
        let made = self.history.lock().unwrap().versions.len();
        let result = now(self.devs[dev].try_sync());
        self.note_returns(dev, made);
        result
    }

    /// A device that got no answer to the push of an edit still holds it as unpushed, so the edit
    /// beats a deletion that the other device made after it had pulled that edit.
    fn note_returns(&self, dev: usize, made: usize) {
        let log = self.devs[dev].v().conflicts(false).unwrap();
        let mut history = self.history.lock().unwrap();
        for version in std::mem::take(&mut history.unanswered[dev]) {
            if log
                .iter()
                .any(|e| e.remote_deleted && e.local.as_ref().and_then(version_of) == Some(version))
            {
                history.returned.insert(version, made);
            }
        }
    }

    fn sync_losing_the_answer(&self, dev: usize) {
        let device = &self.devs[dev];
        self.server.lose_next_push_response();
        let result = self.round(dev);
        self.server.answer_pushes();
        match result {
            Ok(_) => return,
            Err(Error::Offline) => {}
            Err(e) => panic!("{e:?}"),
        }
        let mut history = self.history.lock().unwrap();
        let History {
            ids, unanswered, ..
        } = &mut *history;
        for id in ids.iter().flatten() {
            let vault = device.v();
            let row = vault.item_row(id).unwrap();
            if let Some(row) = row.filter(|r| r.dirty && !r.deleted)
                && self
                    .server
                    .item(id)
                    .is_some_and(|i| i.envelope == row.envelope)
            {
                unanswered[dev].extend(vault.get(id).and_then(version_of));
            }
        }
    }

    fn rejoin(&self, dev: usize) {
        let device = &self.devs[dev];
        self.runtime
            .block_on(join_remote_vault(
                &device.vault,
                &device.backend,
                PW,
                device.info(),
                &config(),
                |_| Ok(()),
            ))
            .unwrap();
        self.connected[dev].store(true, Ordering::Relaxed);
    }

    fn settle(&self) {
        for dev in 0..2 {
            if !self.connected(dev) {
                self.rejoin(dev);
            }
        }
        for dev in [0, 1, 0, 1, 0, 1] {
            self.sync(dev);
        }
    }

    fn check(&self) -> TestCaseResult {
        let [a, b] = &self.devs;
        prop_assert_eq!(a.snapshot(), b.snapshot(), "the devices differ");
        prop_assert_eq!(a.pending() + b.pending(), 0, "something was left to push");

        let names = a.names();
        let logs = [a, b].map(|dev| dev.v().conflicts(false).unwrap());
        let history = self.history.lock().unwrap();
        for (slot, id) in history.ids.iter().enumerate() {
            let Some(id) = id else { continue };
            let end = a.v().get(id).and_then(version_of);
            let logged = |test: &dyn Fn(&ConflictEntry) -> bool| {
                logs.iter().flatten().any(|e| e.item_id == *id && test(e))
            };
            let shows =
                |item: &Option<Item>, version| item.as_ref().and_then(version_of) == Some(version);
            for (version, made) in history.versions.iter().enumerate() {
                if made.slot != slot || end == Some(version) || (end.is_none() && made.deleted) {
                    continue;
                }
                let what = if made.deleted { "deletion" } else { "edit" };
                if let Some(end) = end
                    && made.replaced.contains(&end)
                {
                    prop_assert!(
                        history
                            .returned
                            .get(&end)
                            .is_some_and(|&made| version < made),
                        "{} v{} was undone: the item is back at v{}",
                        what,
                        version,
                        end
                    );
                    continue;
                }
                if history
                    .versions
                    .iter()
                    .any(|v| v.replaced.contains(&version))
                {
                    continue;
                }
                prop_assert!(
                    logged(&|e| if made.deleted {
                        e.local_deleted || e.remote_deleted
                    } else {
                        shows(&e.local, version) || shows(&e.remote, version)
                    }),
                    "{} v{} was dropped without a log entry",
                    what,
                    version
                );
                prop_assert!(
                    made.deleted
                        || slot % 2 == 0
                        || names.contains(&format!("v{version} (conflict copy)")),
                    "the key v{} was dropped without a copy",
                    version
                );
            }
        }
        Ok(())
    }
}

fn sequences() -> ProptestConfig {
    let mut config = ProptestConfig {
        failure_persistence: None,
        ..ProptestConfig::default()
    };
    if config.rng_seed == RngSeed::Random {
        config.rng_seed = RngSeed::Fixed(0);
    }
    config
}

proptest! {
    #![proptest_config(sequences())]

    #[test]
    fn devices_agree_and_lose_nothing(ops in prop::collection::vec(op(), 1..40)) {
        let run = Run::new();
        for op in ops {
            run.apply(op);
        }
        run.settle();
        run.check()?;
    }
}
