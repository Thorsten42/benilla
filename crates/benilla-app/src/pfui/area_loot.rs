//! The host half of ClassicAPI's `C_Loot` (`loot/Scan.cpp`, `Nearby.cpp`, `Request.cpp`,
//! `Unit.cpp`, `UnitItem.cpp`; the VM half is [`benilla_ui::script::pfui_host::area_loot`]).
//!
//! Each frame it feeds the VM the lootable corpses in interact range: units the server flagged
//! lootable for us (`UNIT_DYNFLAG_LOOTABLE` 0x1), inside the melee reach `CanLootNow` measures
//! (`max(rA + rB + 1.333, 5)`). Every request goes out as the engine's sender sends it
//! (`0x5df2a0` with no walk up): refused while mounted, moving, out of reach or with a loot target
//! held, and holding the corpse as the loot target ([`LootLatch`]) once sent.
//!
//! A walk (`LootAllCorpses`, `ScanNearbyLoot`) opens each corpse in turn and claims its
//! `SMSG_LOOT_RESPONSE` before the loot window's handler sees it ([`claim`]): no select, no loot
//! frame, no `LOOT_OPENED`/`LOOT_CLOSED`. It records the corpse; a loot walk takes the coin and
//! the rows, then releases and goes on. Each corpse is checked again as its turn comes (gone, no
//! longer lootable, out of reach: skipped); a send the sender refuses is retried each frame, and
//! one refused for 3 s ends the walk. A corpse the server refuses (it clears the held target) is
//! passed; one silent for 3 s has its held target dropped, as the release answer would. A loot
//! walk remembers a corpse whose window opened empty while it stays lootable and skips it until
//! it leaves view or stops being lootable, or the quest log changes. Each walk ends with
//! `LOOT_SCAN_COMPLETED`.
//!
//! `LootUnit` sends the request and its answer opens the ordinary window; `LootUnitItem` does the
//! same, then takes the first row holding its item once that window is open (3 s at most), or at
//! once when it already is.
// Deviation: a loot walk takes only the rows the server marked ours (ALLOW_LOOT, OWNER), where
// ClassicAPI asks for every row and the server refuses a roll's, a master looter's and a locked
// one with an error each (`CLASSICAPI-FINDINGS.md`). The next corpse is opened on the frame after
// a response, where ClassicAPI sends from inside it.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use benilla_protocol::messages::slot_type;
use benilla_protocol::messages::LootItem;
use benilla_ui::script::live::LiveAsk;
use benilla_ui::script::pfui_host::area_loot::{
    self, LootRequest, ScannedCorpse, UnitItemGate, UnitItemQuery,
};
use benilla_ui::script::UiScript;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use crate::net::{ClientCommand, NetCommands};
use crate::ui_loot::LootLatch;

/// How long one step may wait: an answer the server never sends, or a send the sender keeps
/// refusing (ClassicAPI's `kStepTimeoutMs`; `LootUnitItem` waits 180 frames).
const STEP_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// The sender refused the current corpse for now; retried each frame.
    WaitingToSend,
    /// `CMSG_LOOT` is out; the response is the walk's.
    WaitingForResponse,
    /// The response came; the next corpse goes out on the next frame.
    Answered,
}

struct Walk {
    /// `LootAllCorpses` (true) or `ScanNearbyLoot`.
    loot: bool,
    queue: VecDeque<u64>,
    current: u64,
    step: Step,
    since: Instant,
}

/// `LootUnitItem` waiting for its corpse's window.
struct UnitItem {
    guid: u64,
    item_id: u32,
    since: Instant,
}

#[derive(Resource, Default)]
pub(crate) struct AreaLootWalk {
    walk: Option<Walk>,
    results: Vec<ScannedCorpse>,
    /// The results changed since the VM last read them.
    results_dirty: bool,
    /// Loot-walk corpses whose window opened empty while they stayed lootable.
    empty: HashSet<u64>,
    /// Corpses the walk released, whose release answer is the walk's.
    released: HashSet<u64>,
    unit_item: Option<UnitItem>,
    /// A walk ended and owes the VM `LOOT_SCAN_COMPLETED`.
    finished: bool,
}

pub(super) fn register(app: &mut App) {
    app.init_resource::<AreaLootWalk>();
    app.add_systems(
        Update,
        feed.in_set(super::InputSnapshots)
            .run_if(crate::ui_script::ingame_ui_up),
    );
}

/// The response for the corpse the walk opened, which the walk takes in the loot window's place;
/// whether it was the walk's.
pub(crate) fn claim(
    walk: &mut AreaLootWalk,
    net: &NetCommands,
    guid: u64,
    gold: u32,
    rows: &[LootItem],
) -> bool {
    let Some(w) = walk
        .walk
        .as_mut()
        .filter(|w| w.current == guid && w.step == Step::WaitingForResponse)
    else {
        return false;
    };
    w.step = Step::Answered;
    let loot = w.loot;
    // `VAR_LOOT_LOOTABLE`: 0xFFFFFFFF is the taken sentinel.
    let coin = if gold == u32::MAX { 0 } else { gold };
    let corpse = ScannedCorpse {
        guid,
        coin,
        items: rows.iter().map(|r| (r.item_id, r.count, None)).collect(),
    };
    if loot && coin == 0 && rows.is_empty() {
        walk.empty.insert(guid);
    }
    walk.results.push(corpse);
    walk.results_dirty = true;
    if loot {
        if coin > 0 {
            let _ = net.0.send(ClientCommand::LootMoney);
        }
        for row in rows
            .iter()
            .filter(|row| matches!(row.slot_type, slot_type::ALLOW_LOOT | slot_type::OWNER))
        {
            let _ = net
                .0
                .send(ClientCommand::AutostoreLootItem { slot: row.slot });
        }
    }
    let _ = net.0.send(ClientCommand::LootRelease { guid });
    walk.released.insert(guid);
    true
}

/// A release answer for a corpse the walk released, which no window waits for.
pub(crate) fn claim_release(walk: &mut AreaLootWalk, guid: u64) -> bool {
    walk.released.remove(&guid)
}

/// The engine's sender's inputs (`0x5df2a0`, `CanLootNow 0x5ec110`), for a corpse in view.
#[derive(SystemParam)]
pub(crate) struct Sender<'w, 's> {
    me: Query<
        'w,
        's,
        (&'static crate::net::ObjectStore, &'static Transform),
        With<crate::net::SelfPlayer>,
    >,
    units: Query<
        'w,
        's,
        (
            &'static crate::net::Guid,
            &'static crate::net::ObjectStore,
            &'static Transform,
        ),
    >,
    player: Option<Res<'w, crate::player::Player>>,
}

impl Sender<'_, '_> {
    /// `Request::IsLootable` and `InReach` for the unit `guid`; `None` when it is not in view.
    fn corpse(&self, guid: u64) -> Option<(bool, bool)> {
        let (my_store, my_place) = self.me.single().ok()?;
        let (_, store, place) = self.units.iter().find(|(g, ..)| g.0 == guid)?;
        if !store.is_unit() {
            return None;
        }
        let lootable = store.0.unit_dynamic_flags() & 0x1 != 0;
        let reach = crate::target::cursor_mode::melee_reach(store, my_store);
        let in_reach = place.translation.distance_squared(my_place.translation) <= reach * reach;
        Some((lootable, in_reach))
    }

    fn mounted(&self) -> bool {
        self.me
            .single()
            .is_ok_and(|(store, _)| store.0.unit_mount_display_id() != 0)
    }

    fn moving(&self) -> bool {
        self.player
            .as_deref()
            .is_some_and(|p| p.move_flags() & crate::creature_anim::move_flags::INTEGRATED != 0)
    }

    /// Whether the sender would send for `guid` now: mounted (the click's gate), the reach and no
    /// loot target held (`CanLootNow`), not moving.
    fn admits(&self, guid: u64, latch: Option<u64>) -> bool {
        !self.mounted()
            && latch.is_none()
            && !self.moving()
            && self.corpse(guid).is_some_and(|(_, in_reach)| in_reach)
    }
}

/// `Request::Send`: the request goes out and the corpse is held as the loot target; whether it
/// went.
fn send(sender: &Sender, latch: &mut LootLatch, net: &NetCommands, guid: u64) -> bool {
    if !sender.admits(guid, latch.0) {
        return false;
    }
    let _ = net.0.send(ClientCommand::Loot { guid });
    latch.0 = Some(guid);
    true
}

/// `Request::ReleaseIfUnanswered`: a request the server never answered still holds the target,
/// which blocks all looting; it is dropped as the release answer drops it, with no packet.
fn release_if_unanswered(latch: &mut LootLatch, guid: u64) {
    if latch.0 == Some(guid) {
        latch.0 = None;
    }
}

/// `LootUnitItem`'s gate at the call, read off the open window and the sender.
#[derive(SystemParam)]
pub(crate) struct AreaLootLive<'w, 's> {
    loot: Option<Res<'w, crate::ui_loot::LootState>>,
    latch: Option<Res<'w, LootLatch>>,
    sender: Sender<'w, 's>,
}

impl crate::script_calls::live::LiveFamily for AreaLootLive<'_, '_> {
    fn answer(&mut self, ask: &mut LiveAsk<'_>) -> bool {
        // A pending `LootUnitItem` is the VM's to refuse ([`area_loot::set_unit_item_pending`]).
        ask.answer(|q: &UnitItemQuery| {
            let loot = self.loot.as_deref()?;
            if loot.source() == Some(q.guid) {
                return Some(UnitItemGate::Open(loot.row_of(q.item_id)));
            }
            let latch = self.latch.as_deref().and_then(|l| l.0);
            Some(if self.sender.admits(q.guid, latch) {
                UnitItemGate::Send
            } else {
                UnitItemGate::Refused
            })
        })
    }
}

#[allow(clippy::too_many_arguments)] // a Bevy system's inputs
fn feed(
    script: Option<NonSend<UiScript>>,
    mut state: ResMut<AreaLootWalk>,
    net: Res<NetCommands>,
    loot: Res<crate::ui_loot::LootState>,
    mut latch: ResMut<LootLatch>,
    sender: Sender,
    quests: Option<Res<crate::ui_quest_log::QuestLog>>,
) {
    let Some(script) = script else { return };
    let lua = script.lua();
    let now = Instant::now();
    let state = &mut *state;
    // The lootable corpses in reach; an empty corpse is forgotten once its unit is gone or no
    // longer lootable, and all of them when the quest log changes.
    let mut lootable = HashSet::new();
    let mut nearby = Vec::new();
    if let Ok((my_store, my_place)) = sender.me.single() {
        for (guid, store, place) in &sender.units {
            if !store.is_unit() || store.0.unit_dynamic_flags() & 0x1 == 0 {
                continue;
            }
            lootable.insert(guid.0);
            let reach = crate::target::cursor_mode::melee_reach(store, my_store);
            if place.translation.distance_squared(my_place.translation) <= reach * reach {
                nearby.push(guid.0);
            }
        }
    }
    nearby.sort_unstable();
    state.empty.retain(|guid| lootable.contains(guid));
    if quests.is_some_and(|q| q.is_changed()) {
        state.empty.clear();
    }
    area_loot::set_nearby(lua, nearby.clone());
    for request in area_loot::take_requests(lua) {
        match request {
            LootRequest::Scan | LootRequest::LootAll { .. } => {
                // The VM refuses a second walk while one runs.
                if state.walk.is_some() {
                    continue;
                }
                let (loot, max) = match request {
                    LootRequest::LootAll { max } => (true, max),
                    _ => (false, None),
                };
                state.results.clear();
                state.results_dirty = true;
                let queue: VecDeque<u64> = nearby
                    .iter()
                    .copied()
                    .filter(|g| !(loot && state.empty.contains(g)))
                    .take(max.map_or(usize::MAX, |m| m as usize))
                    .collect();
                if queue.is_empty() {
                    state.finished = true;
                } else {
                    state.walk = Some(Walk {
                        loot,
                        queue,
                        current: 0,
                        step: Step::Answered,
                        since: now,
                    });
                }
            }
            LootRequest::Unit { guid } => {
                send(&sender, &mut latch, &net, guid);
            }
            LootRequest::UnitItem { guid, item_id } => {
                if state.unit_item.is_none() && send(&sender, &mut latch, &net, guid) {
                    state.unit_item = Some(UnitItem {
                        guid,
                        item_id,
                        since: now,
                    });
                }
            }
            LootRequest::TakeRow { slot } => {
                let _ = net.0.send(ClientCommand::AutostoreLootItem { slot });
            }
        }
    }
    // `LootUnitItem`: the item once its corpse's window is open.
    if let Some(wait) = state.unit_item.as_ref() {
        if loot.source() == Some(wait.guid) {
            if let Some(slot) = loot.row_of(wait.item_id) {
                let _ = net.0.send(ClientCommand::AutostoreLootItem { slot });
            }
            state.unit_item = None;
        } else if now.duration_since(wait.since) >= STEP_TIMEOUT {
            release_if_unanswered(&mut latch, wait.guid);
            state.unit_item = None;
        }
    }
    // The walk's step (`Scan.cpp`'s `OnTick`, `TryStartNext`, `SendCurrent`).
    if let Some(walk) = state.walk.as_mut() {
        let timed_out = now.duration_since(walk.since) >= STEP_TIMEOUT;
        let mut advance = match walk.step {
            Step::Answered => true,
            // Still refused: every corpse left would be refused the same way.
            Step::WaitingToSend if timed_out => {
                state.finished = true;
                false
            }
            Step::WaitingToSend => false,
            // The server refused the corpse: its answer cleared the held target.
            Step::WaitingForResponse if latch.0 != Some(walk.current) => true,
            Step::WaitingForResponse if timed_out => {
                release_if_unanswered(&mut latch, walk.current);
                true
            }
            Step::WaitingForResponse => false,
        };
        if walk.step == Step::WaitingToSend && !state.finished {
            // Retry the send of the current corpse, or pass it when it no longer qualifies.
            match sender.corpse(walk.current) {
                Some((true, true)) => {
                    if send(&sender, &mut latch, &net, walk.current) {
                        walk.step = Step::WaitingForResponse;
                        walk.since = now;
                    }
                }
                _ => advance = true,
            }
        }
        while advance && !state.finished {
            advance = false;
            let Some(guid) = walk.queue.pop_front() else {
                state.finished = true;
                break;
            };
            walk.current = guid;
            walk.step = Step::WaitingToSend;
            walk.since = now;
            match sender.corpse(guid) {
                Some((true, true)) => {
                    if send(&sender, &mut latch, &net, guid) {
                        walk.step = Step::WaitingForResponse;
                    }
                }
                _ => advance = true,
            }
        }
    }
    area_loot::set_unit_item_pending(lua, state.unit_item.is_some());
    if std::mem::take(&mut state.results_dirty) {
        area_loot::set_results(lua, state.results.clone());
    }
    if std::mem::take(&mut state.finished) {
        state.walk = None;
        area_loot::set_in_progress(lua, false);
        benilla_ui::script::pfui_host::fire_pfui_event(lua, "LOOT_SCAN_COMPLETED", vec![]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(slot: u8, item_id: u32, slot_type: u8) -> LootItem {
        LootItem {
            slot,
            item_id,
            count: 1,
            display_info_id: 0,
            random_property_id: 0,
            slot_type,
        }
    }

    fn walking(loot: bool, guid: u64) -> AreaLootWalk {
        AreaLootWalk {
            walk: Some(Walk {
                loot,
                queue: VecDeque::new(),
                current: guid,
                step: Step::WaitingForResponse,
                since: Instant::now(),
            }),
            ..Default::default()
        }
    }

    /// A loot walk's claim takes the coin and the rows the server marked ours (ALLOW_LOOT, OWNER),
    /// then releases; a scan only reads and releases; a response for another corpse, or a second
    /// one, is the loot window's; only a window that opened empty is remembered as empty.
    #[test]
    fn the_walk_takes_what_its_mode_asks() {
        let (tx, rx) = crossbeam_channel::unbounded();
        let net = NetCommands(tx);
        let mut walk = walking(true, 7);
        let rows = [
            row(0, 2589, slot_type::ALLOW_LOOT),
            row(1, 3000, slot_type::ROLL_ONGOING),
            row(2, 4000, slot_type::OWNER),
        ];
        assert!(
            !claim(&mut walk, &net, 8, 50, &rows),
            "another corpse's window"
        );
        assert!(claim(&mut walk, &net, 7, 50, &rows));
        assert!(!claim(&mut walk, &net, 7, 50, &rows), "answered once");
        let sent: Vec<_> = rx.try_iter().collect();
        assert!(matches!(
            sent.as_slice(),
            [
                ClientCommand::LootMoney,
                ClientCommand::AutostoreLootItem { slot: 0 },
                ClientCommand::AutostoreLootItem { slot: 2 },
                ClientCommand::LootRelease { guid: 7 },
            ]
        ));
        assert_eq!(walk.results.len(), 1);
        assert_eq!(walk.results[0].coin, 50);
        assert_eq!(walk.results[0].items.len(), 3);
        assert!(walk.results_dirty, "the results reach the VM as they come");
        assert!(claim_release(&mut walk, 7) && !claim_release(&mut walk, 7));

        let mut locked = walking(true, 9);
        assert!(claim(
            &mut locked,
            &net,
            9,
            0,
            &[row(0, 3000, slot_type::LOCKED)]
        ));
        assert!(!locked.empty.contains(&9), "a window with rows is retried");
        let mut empty = walking(true, 10);
        assert!(claim(&mut empty, &net, 10, u32::MAX, &[]));
        assert!(empty.empty.contains(&10), "an empty window is remembered");
        assert_eq!(empty.results[0].coin, 0, "the taken-coin sentinel reads 0");
        let _ = rx.try_iter().count();

        let mut scan = walking(false, 5);
        assert!(claim(&mut scan, &net, 5, 10, &[]));
        assert!(!scan.empty.contains(&5), "a scan remembers nothing");
        assert!(matches!(
            rx.try_iter().collect::<Vec<_>>().as_slice(),
            [ClientCommand::LootRelease { guid: 5 }]
        ));
        assert!(
            !claim(&mut AreaLootWalk::default(), &net, 6, 0, &rows),
            "no walk"
        );
    }

    /// A request the server never answered gives its held target up; one answered (another
    /// target held now) is left alone.
    #[test]
    fn an_unanswered_request_drops_only_its_own_target() {
        let mut latch = LootLatch(Some(7));
        release_if_unanswered(&mut latch, 8);
        assert_eq!(latch.0, Some(7));
        release_if_unanswered(&mut latch, 7);
        assert_eq!(latch.0, None);
    }
}
