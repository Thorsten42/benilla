//! The layer's bag moves as ClassicAPI sends them: `C_Container.SwapItems` and `MoveItem` go out
//! as they are made (`container/SwapItems.cpp`, `MoveItem.cpp`, fire and forget), and a sort's
//! round goes out in one frame, each item it relocates locked and waited on as the DLL's sort
//! waits (`container/SortBags.cpp`). A move of a whole stack goes as a swap, because the 1.12
//! server's SplitItem rejects a count equal to the source's (Tortoise Player.cpp:13044).
//!
//! Follows ClassicAPI's `container/SortBags.cpp`, `container/SwapItems.cpp`,
//! `container/MoveItem.cpp`.

use benilla_ui::script::ContainerMove;

/// One bag slot as the host reads it at the send.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Slot {
    pub guid: u64,
    pub id: u32,
    pub count: u32,
    pub max_stack: u32,
    pub locked: bool,
}

/// How long a sort's round may wait with no new answer before its stragglers are released
/// (`kSettleMs`); each answer restarts it.
const SETTLE: f64 = 3.0;

/// One answer a sort's round waits for (`Wait`): the item's lock to clear (a relocation or a
/// whole-stack merge), or its stack count to reach `count` (a split or a partial merge, which
/// change no slot's item, so nothing clears a lock on them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Wait {
    guid: u64,
    count: Option<u32>,
}

/// One move to send, and the items the host locks once it is out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Send {
    pub movement: ContainerMove,
    pub lock: Vec<u64>,
}

#[derive(Default)]
pub struct Executor {
    queue: Vec<(ContainerMove, bool)>,
    waiting: Vec<Wait>,
    pending: usize,
    deadline: f64,
}

impl Executor {
    pub fn enqueue(&mut self, moves: impl IntoIterator<Item = (ContainerMove, bool)>) {
        self.queue.extend(moves);
    }

    /// A move not yet sent, or a sort's round still waiting for its answers.
    pub fn busy(&self) -> bool {
        !self.queue.is_empty() || !self.waiting.is_empty()
    }

    pub fn clear(&mut self) {
        self.queue.clear();
        self.waiting.clear();
        self.pending = 0;
    }

    /// The round's wait (`OnTick`), then every queued move. `item` reads a live item by guid: its
    /// stack count and whether it is locked, `None` once it is gone (a merge destroyed it).
    /// Returns the moves to send and the locks the deadline releases.
    pub fn next(
        &mut self,
        now: f64,
        read: impl Fn(i64, u32) -> Option<Slot>,
        item: impl Fn(u64) -> Option<(u32, bool)>,
    ) -> (Vec<Send>, Vec<u64>) {
        let release = self.settle(now, &item);
        let before = self.waiting.len();
        let mut sends = Vec::new();
        for (movement, sort) in std::mem::take(&mut self.queue) {
            if let Some(send) = self.send(movement, sort, &read) {
                sends.push(send);
            }
        }
        // A round's start (`BeginWait`).
        if self.waiting.len() != before {
            self.pending = self.waiting.len();
            self.deadline = now + SETTLE;
        }
        (sends, release)
    }

    /// The running round's answers: over once none is pending; a change in the count of pending
    /// ones restarts the deadline; past it, the stragglers' locks are released.
    fn settle(&mut self, now: f64, item: &impl Fn(u64) -> Option<(u32, bool)>) -> Vec<u64> {
        if self.waiting.is_empty() {
            return Vec::new();
        }
        let waiting = |w: &Wait| match (item(w.guid), w.count) {
            (None, _) => false,
            (Some((_, locked)), None) => locked,
            (Some((count, _)), Some(want)) => count != want,
        };
        let pending = self.waiting.iter().filter(|w| waiting(w)).count();
        if pending != 0 {
            if pending != self.pending {
                self.pending = pending;
                self.deadline = now + SETTLE;
                return Vec::new();
            }
            if now < self.deadline {
                return Vec::new();
            }
        }
        let release = self
            .waiting
            .iter()
            .filter(|w| w.count.is_none() && waiting(w))
            .map(|w| w.guid)
            .collect();
        self.waiting.clear();
        self.pending = 0;
        release
    }

    /// One move at its send. An addon's goes out as made, a whole-stack count as a swap; the
    /// server refuses what it will not do. A sort's move skips a slot that is gone, empty or
    /// locked (the DLL never plans one) and records what its round waits for.
    fn send(
        &mut self,
        movement: ContainerMove,
        sort: bool,
        read: &impl Fn(i64, u32) -> Option<Slot>,
    ) -> Option<Send> {
        let src = read(movement.src_bag, movement.src_slot);
        let dst = read(movement.dst_bag, movement.dst_slot);
        let mut wire = movement;
        if let (Some(count), Some(src)) = (wire.count, src) {
            if count == src.count {
                wire.count = None;
            }
        }
        if !sort {
            return Some(Send {
                movement: wire,
                lock: Vec::new(),
            });
        }
        let (src, dst) = src.zip(dst)?;
        if src.guid == 0 || src.count == 0 || src.locked || dst.locked {
            return None;
        }
        let mut lock = Vec::new();
        let same = dst.guid != 0 && dst.id == src.id;
        match wire.count {
            // A split: only the counts move.
            Some(count) => {
                self.expect(src.guid, src.count.saturating_sub(count));
                if same {
                    self.expect(dst.guid, dst.count + count);
                }
            }
            // A merge into a stack with room: a whole one destroys its source.
            None if same && dst.count < src.max_stack => {
                let merged = (src.max_stack - dst.count).min(src.count);
                if merged == src.count {
                    lock.push(src.guid);
                } else {
                    self.expect(src.guid, src.count - merged);
                }
                self.expect(dst.guid, dst.count + merged);
            }
            // A relocation or a swap: each item that moves.
            None => {
                lock.push(src.guid);
                if dst.guid != 0 {
                    lock.push(dst.guid);
                }
            }
        }
        self.waiting
            .extend(lock.iter().map(|&guid| Wait { guid, count: None }));
        Some(Send {
            movement: wire,
            lock,
        })
    }

    fn expect(&mut self, guid: u64, count: u32) {
        self.waiting.push(Wait {
            guid,
            count: Some(count),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    fn movement(src: u32, dst: u32, count: Option<u32>) -> ContainerMove {
        ContainerMove {
            src_bag: 0,
            src_slot: src,
            dst_bag: 0,
            dst_slot: dst,
            count,
        }
    }
    fn stack(guid: u64, count: u32) -> Slot {
        Slot {
            guid,
            id: 117,
            count,
            max_stack: 20,
            locked: false,
        }
    }

    /// An addon's moves all go out in the frame they were made, a whole-stack count as a swap,
    /// and nothing waits for them.
    #[test]
    fn an_addons_moves_go_out_at_once() {
        let slots = [Slot::default(), stack(1, 18), stack(2, 5), stack(3, 1)];
        let read = |_, slot: u32| slots.get(slot as usize).copied();
        let mut worker = Executor::default();
        worker.enqueue([
            (movement(2, 1, Some(2)), false),
            (movement(2, 3, Some(5)), false),
        ]);
        let (sends, release) = worker.next(0., read, |_| None);
        assert_eq!(
            sends.iter().map(|s| s.movement.clone()).collect::<Vec<_>>(),
            [movement(2, 1, Some(2)), movement(2, 3, None)]
        );
        assert!(sends.iter().all(|s| s.lock.is_empty()) && release.is_empty());
        assert!(!worker.busy());
    }

    /// A sort's round goes out in one frame: a relocated or swapped item is locked and waited on
    /// until its lock clears, a whole-stack merge's source too (gone counts as settled), a
    /// partial merge's stacks by their counts.
    #[test]
    fn a_sort_round_locks_what_it_relocates_and_waits_for_every_answer() {
        let slots = [
            stack(1, 18),
            Slot {
                guid: 2,
                id: 6948,
                count: 1,
                max_stack: 1,
                locked: false,
            },
            Slot::default(),
            stack(4, 5),
            stack(5, 15),
        ];
        let read = |_, slot: u32| slots.get(slot as usize).copied();
        let items = RefCell::new(HashMap::from([
            (1, (18, false)),
            (2, (1, false)),
            (4, (5, false)),
            (5, (15, false)),
        ]));
        let item = |guid| items.borrow().get(&guid).copied();
        let mut worker = Executor::default();
        worker.enqueue([(movement(0, 1, None), true), (movement(3, 4, None), true)]);
        let (sends, _) = worker.next(0., read, item);
        assert_eq!(sends[0].lock, [1, 2], "a swap locks both items");
        assert_eq!(sends[1].lock, [4], "a whole-stack merge locks its source");
        for guid in [1, 2, 4] {
            items.borrow_mut().get_mut(&guid).unwrap().1 = true;
        }
        assert!(worker.busy());
        // The swap answered: both unlocked; the merge's source is gone, its target not counted.
        items.borrow_mut().get_mut(&1).unwrap().1 = false;
        items.borrow_mut().get_mut(&2).unwrap().1 = false;
        items.borrow_mut().remove(&4);
        let _ = worker.next(0.5, read, item);
        assert!(worker.busy(), "the merge's target still reads 15");
        items.borrow_mut().get_mut(&5).unwrap().0 = 20;
        let (_, release) = worker.next(0.6, read, item);
        assert!(release.is_empty() && !worker.busy());
    }

    /// A round whose server went quiet is given up 3 s after its last answer; the stragglers'
    /// locks are released. A locked slot is never moved.
    #[test]
    fn a_quiet_round_releases_its_stragglers_and_a_locked_slot_stays() {
        let slots = [stack(1, 3), Slot::default(), stack(3, 2)];
        let read = |_, slot: u32| slots.get(slot as usize).copied();
        let items = RefCell::new(HashMap::from([(1, (3, true)), (3, (2, false))]));
        let item = |guid| items.borrow().get(&guid).copied();
        let mut worker = Executor::default();
        worker.enqueue([(movement(0, 1, None), true)]);
        assert_eq!(worker.next(0., read, item).0[0].lock, [1]);
        assert!(worker.next(2.9, read, item).1.is_empty());
        let (_, release) = worker.next(3.1, read, item);
        assert_eq!(release, [1]);
        assert!(!worker.busy());
        let locked = |_, slot: u32| {
            slots.get(slot as usize).copied().map(|mut s| {
                s.locked = s.guid == 3;
                s
            })
        };
        worker.enqueue([(movement(2, 1, None), true)]);
        assert!(worker.next(4., locked, item).0.is_empty());
        assert!(!worker.busy());
    }
}
