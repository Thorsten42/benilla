//! Nampower's `DisenchantAll(itemIdOrName | quality, [includeSoulbound])`: Disenchant cast on every
//! matching bag item, one after another ([`benilla_pfui::nampower`] takes the call and resolves a
//! name to its item ID; pfUI's `/disenchantall` makes it).
//!
//! Follows Nampower's `player_scripts.cpp` (`TryDisenchant`) and `items.cpp`
//! (`FindPlayerItem`, `FindPlayerDisenchantItem`).
//!
//! - **The filter:** an item ID takes that item, whatever it is; a quality set (`greens`, `blues`,
//!   `purples`) takes Uncommon, Rare and Epic weapons and armor (class 2 and 4), never a quest
//!   item (class 12, or one that starts a quest), and a soulbound one only when asked for.
//! - **A step:** the next matching item, bag 0 to 4 and slot by slot, is announced through
//!   `GetContainerItemLink` ("Disenchanting <link> move during cast to cancel.") and cast at as a
//!   player does it: Disenchant through the ladder, which arms the targeting cursor, then the bag
//!   click's own bind (`pick_item`), with every check that click makes.
//! - **Its end:** no item left stops the run with "No more items to disenchant.".
// Deviation: a step ends when its item leaves the bag (a stuck one stops the run after
// [`STEP_TIMEOUT`] with "Disenchant interrupted or failed."); Nampower tries again 5 s after each
// cast and stops silently at any Disenchant failure. A cast the player started is waited for.
// Deviation: only the bags are searched. Nampower's `FindPlayerItem` looks at the worn slots
// first (an ID or name run would cast at worn gear), then the bags, the open bank and the keyring.
// Deviation: a backpack item's line names its link. Nampower passes the inventory slot (24-39)
// to `GetContainerItemLink(0, …)`, which answers nil, so it prints no line for one.

use std::time::{Duration, Instant};

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

/// Disenchant's spell ID.
pub(crate) const DISENCHANT: u32 = 13_262;
const ITEM_CLASS_WEAPON: u32 = 2;
const ITEM_CLASS_ARMOR: u32 = 4;
const ITEM_CLASS_QUEST: u32 = 12;

/// How long a step waits for its item to leave the bag: the 3 s cast, the server's round trip and
/// slack. Too short stops a run on a laggy step.
const STEP_TIMEOUT: Duration = Duration::from_secs(10);

/// What a run takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Filter {
    ItemId(u32),
    Qualities(Vec<u32>),
}

impl Filter {
    /// The ask as the layer hands it over: a number is an item ID (0 takes nothing); text whose
    /// `|` tokens include `greens`, `blues` or `purples` (any case, untrimmed) is those qualities.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        if let Ok(id) = text.parse::<u32>() {
            return (id != 0).then_some(Filter::ItemId(id));
        }
        let mut qualities = Vec::new();
        for token in text.split('|') {
            for (word, quality) in [("greens", 2), ("blues", 3), ("purples", 4)] {
                if token.eq_ignore_ascii_case(word) && !qualities.contains(&quality) {
                    qualities.push(quality);
                }
            }
        }
        (!qualities.is_empty()).then_some(Filter::Qualities(qualities))
    }

    /// Whether the filter takes an item of `entry`, `quality` and `class` (`start_quest` is the
    /// quest it starts, 0 for none; `bound` whether it is soulbound and not asked for).
    pub(crate) fn takes(
        &self,
        entry: u32,
        quality: u32,
        class: u32,
        start_quest: u32,
        bound: bool,
    ) -> bool {
        match self {
            Filter::ItemId(id) => entry == *id,
            Filter::Qualities(set) => {
                class != ITEM_CLASS_QUEST
                    && start_quest == 0
                    && !bound
                    && matches!(class, ITEM_CLASS_WEAPON | ITEM_CLASS_ARMOR)
                    && set.contains(&quality)
            }
        }
    }
}

/// A run in progress.
#[derive(Resource, Default)]
pub(crate) struct DisenchantRun {
    filter: Option<Filter>,
    include_soulbound: bool,
    /// The item the current step cast at, and when it stops waiting for it to leave.
    step: Option<(u64, Instant)>,
}

/// What the driver does this frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Idle,
    Waiting,
    /// Cast at this item, in bag `bag` and Lua slot `slot`.
    Cast {
        guid: u64,
        bag: i64,
        slot: u32,
    },
    /// Stop, with the chat line to show.
    Stop(&'static str),
}

pub(crate) const CHAT_NO_MORE: &str = "No more items to disenchant.";
pub(crate) const CHAT_FAILED: &str = "Disenchant interrupted or failed.";

impl DisenchantRun {
    /// Start, or restart with a new filter: a second call replaces the running one.
    pub(crate) fn start(&mut self, filter: Filter, include_soulbound: bool) {
        self.filter = Some(filter);
        self.include_soulbound = include_soulbound;
        self.step = None;
    }

    pub(crate) fn running(&self) -> bool {
        self.filter.is_some()
    }

    pub(crate) fn stop(&mut self) {
        self.filter = None;
        self.step = None;
    }

    /// The step sent at `guid` now.
    pub(crate) fn armed(&mut self, guid: u64, now: Instant) {
        self.step = Some((guid, now + STEP_TIMEOUT));
    }

    /// This frame's step. `still_there` answers whether an item is still in the bags; `next`
    /// finds the next matching item.
    pub(crate) fn advance(
        &mut self,
        now: Instant,
        in_flight: bool,
        still_there: impl Fn(u64) -> bool,
        next: impl Fn(&Filter, bool) -> Option<(u64, i64, u32)>,
    ) -> Step {
        let Some(filter) = self.filter.clone() else {
            return Step::Idle;
        };
        if let Some((guid, deadline)) = self.step {
            if in_flight {
                return Step::Waiting;
            }
            if still_there(guid) {
                if now < deadline {
                    return Step::Waiting;
                }
                self.stop();
                return Step::Stop(CHAT_FAILED);
            }
            self.step = None;
        } else if in_flight {
            return Step::Waiting;
        }
        match next(&filter, self.include_soulbound) {
            Some((guid, bag, slot)) => Step::Cast { guid, bag, slot },
            None => {
                self.stop();
                Step::Stop(CHAT_NO_MORE)
            }
        }
    }
}

/// The host state a step reads and the cast it sends.
#[derive(SystemParam)]
pub(crate) struct DisenchantDrive<'w, 's> {
    run: ResMut<'w, DisenchantRun>,
    targeting: crate::spell::cast_target::CastTargeting<'w, 's>,
    ladder: crate::spell::CastLadder<'w, 's>,
    enchants: Option<Res<'w, crate::items::Enchants>>,
    parked: ResMut<'w, crate::spell::targeting::EnchantConfirmItem>,
}

/// The chat line a frame's step leaves, which the DLL prints through `DEFAULT_CHAT_FRAME`.
enum Line {
    /// The step's item, by its bag and Lua slot.
    Casting(i64, u32),
    Stop(&'static str),
}

impl Line {
    fn chunk(&self) -> String {
        match self {
            Line::Casting(bag, slot) => format!(
                "local itemLink = GetContainerItemLink({bag}, {slot}); if itemLink then \
                 DEFAULT_CHAT_FRAME:AddMessage(\"Disenchanting \" .. itemLink .. \" move during \
                 cast to cancel.\") end"
            ),
            Line::Stop(text) => format!("DEFAULT_CHAT_FRAME:AddMessage(\"{text}\")"),
        }
    }
}

impl DisenchantDrive<'_, '_> {
    /// Take the runs the VM asked for, then one step, and the chat line it leaves.
    fn drive(&mut self, asks: Vec<(String, bool)>) -> Option<Line> {
        for (filter, include_soulbound) in asks {
            match Filter::parse(&filter) {
                Some(filter) => self.run.start(filter, include_soulbound),
                None => debug!("disenchant: {filter:?} names nothing; not started"),
            }
        }
        if !self.run.running() {
            return None;
        }
        let now = Instant::now();
        let Some(store) = self.ladder.objects.player_fields() else {
            self.run.stop();
            return None;
        };
        let objects = &self.ladder.objects;
        let in_bags = |slot_guid: &dyn Fn(i64, u8) -> Option<u64>, guid: u64| {
            (0i64..=4).any(|bag| (0u8..36).any(|slot| slot_guid(bag, slot) == Some(guid)))
        };
        let slot_guid = |bag: i64, slot: u8| crate::ui_items::slot_guid(store, bag, slot, objects);
        let enchants = self.enchants.as_deref();
        let items = &self.ladder.items;
        let next = |filter: &Filter, include_soulbound: bool| {
            (0i64..=4).find_map(|bag| {
                (0u8..36).find_map(|slot| {
                    let guid = slot_guid(bag, slot)?;
                    let fields = objects.object(guid)?;
                    let entry = fields.object_entry()?;
                    // A record still on its way is skipped this frame, not refused.
                    let t = items.template(entry, guid, crate::query_cache::Ask::Read)?;
                    let bound = !include_soulbound
                        && crate::items::already_bound(fields, t.flags, enchants);
                    filter
                        .takes(entry, t.quality, t.class, t.start_quest, bound)
                        .then(|| (guid, bag, u32::from(slot) + 1))
                })
            })
        };
        let in_flight = self.ladder.pending.current().is_some();
        let step = self
            .run
            .advance(now, in_flight, |g| in_bags(&slot_guid, g), next);
        let mut announce = None;
        match step {
            Step::Idle | Step::Waiting => {}
            Step::Stop(line) => announce = Some(Line::Stop(line)),
            Step::Cast { guid, bag, slot } => {
                announce = Some(Line::Casting(bag, slot));
                debug!("disenchant: casting at item {guid:#x} (bag {bag}, slot {slot})");
                // As the player does it: the spell arms the item cursor through the ladder, then
                // the bag click binds the item with every check that click makes.
                self.ladder.send(
                    DISENCHANT,
                    &self.targeting.context(),
                    crate::spell::CastCommit::Spell,
                );
                let _ = crate::spell::targeting::pick_item(
                    &mut self.ladder,
                    self.enchants.as_deref(),
                    &mut self.parked,
                    benilla_ui::script::ItemPick {
                        bag,
                        slot,
                        may_cast: true,
                    },
                );
                self.run.armed(guid, now);
            }
        }
        announce
    }
}

pub(super) fn register(app: &mut App) {
    app.init_resource::<DisenchantRun>().add_systems(
        Update,
        // Among the frame's other engine casts: after the arrival's and the melee probe's.
        drive_disenchant
            .in_set(crate::target::EngineCasts)
            .after(benilla_world::terrain_stream::AreaAuthoritySet)
            .run_if(crate::ui_script::ingame_ui_up),
    );
}

/// Nampower's sequencer, once a frame: the runs `DisenchantAll` asked for, then a step.
pub(crate) fn drive_disenchant(
    mut vm: crate::script_calls::VmWith<DisenchantDrive<'static, 'static>>,
) {
    // Idle (no run, nothing asked): no engine turn and no host lent, every frame.
    let asked = vm.peek(|script| {
        script.is_some_and(|s| benilla_pfui::nampower::has_disenchant_asks(s.lua()))
    });
    if !asked && !vm.own().run.running() {
        return;
    }
    vm.turn(|script, mut drive| {
        let asks = script
            .as_deref()
            .map(|s| benilla_pfui::nampower::take_disenchant_asks(s.lua()))
            .unwrap_or_default();
        if let (Some(line), Some(script)) = (drive.drive(asks), script) {
            if let Err(error) = script.lua().load(line.chunk()).exec() {
                debug!("disenchant: the chat line failed: {error}");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filter_grammar_is_the_dlls() {
        assert_eq!(Filter::parse("12345"), Some(Filter::ItemId(12_345)));
        assert_eq!(Filter::parse("0"), None);
        assert_eq!(Filter::parse("GREENS"), Some(Filter::Qualities(vec![2])));
        assert_eq!(
            Filter::parse("greens|blues|purples"),
            Some(Filter::Qualities(vec![2, 3, 4]))
        );
        // Tokens are not trimmed, and one keyword among other text is enough.
        assert_eq!(
            Filter::parse("greens | blues|purples"),
            Some(Filter::Qualities(vec![4]))
        );
        assert_eq!(
            Filter::parse("greens|Linen Cloth"),
            Some(Filter::Qualities(vec![2]))
        );
        assert_eq!(Filter::parse("Linen Cloth"), None);
        let greens = Filter::Qualities(vec![2, 4]);
        assert!(greens.takes(1, 4, 2, 0, false) && greens.takes(1, 2, 4, 0, false));
        assert!(!greens.takes(1, 3, 2, 0, false), "blues are not asked for");
        assert!(
            !greens.takes(1, 2, 9, 0, false),
            "quality mode takes weapons and armor only"
        );
        assert!(!greens.takes(1, 2, 4, 0, true), "soulbound, not asked for");
        assert!(!greens.takes(1, 2, 12, 0, false) && !greens.takes(1, 2, 4, 9, false));
        // An item ID takes its item whatever it is (`FindPlayerItem` checks nothing else).
        assert!(Filter::ItemId(7).takes(7, 2, 12, 0, true));
        assert!(Filter::ItemId(7).takes(7, 2, 4, 123, false));
        assert!(!Filter::ItemId(7).takes(8, 2, 4, 0, false));
    }

    #[test]
    fn a_step_ends_when_its_item_leaves_and_a_stuck_one_stops_the_run() {
        let t0 = Instant::now();
        let mut run = DisenchantRun::default();
        assert_eq!(run.advance(t0, false, |_| true, |_, _| None), Step::Idle);
        let items = std::cell::RefCell::new(vec![(0xa1u64, 0i64, 1u32), (0xa2, 0, 2)]);
        let next = |_: &Filter, _: bool| items.borrow().first().copied();
        run.start(Filter::Qualities(vec![2]), false);
        assert_eq!(
            run.advance(t0, false, |_| true, next),
            Step::Cast {
                guid: 0xa1,
                bag: 0,
                slot: 1
            }
        );
        run.armed(0xa1, t0);
        assert_eq!(
            run.advance(t0, true, |_| true, next),
            Step::Waiting,
            "mid-cast"
        );
        assert_eq!(
            run.advance(t0, false, |_| true, next),
            Step::Waiting,
            "removal in flight"
        );
        items.borrow_mut().remove(0);
        assert_eq!(
            run.advance(t0, false, |g| g != 0xa1, next),
            Step::Cast {
                guid: 0xa2,
                bag: 0,
                slot: 2
            }
        );
        run.armed(0xa2, t0);
        items.borrow_mut().remove(0);
        assert_eq!(
            run.advance(t0, false, |_| false, next),
            Step::Stop(CHAT_NO_MORE)
        );
        assert!(!run.running());

        run.start(Filter::ItemId(7), false);
        let one = |_: &Filter, _: bool| Some((0xb1u64, 0i64, 3u32));
        assert!(matches!(
            run.advance(t0, false, |_| true, one),
            Step::Cast { .. }
        ));
        run.armed(0xb1, t0);
        assert_eq!(
            run.advance(t0 + STEP_TIMEOUT, false, |_| true, one),
            Step::Stop(CHAT_FAILED)
        );
        assert!(!run.running());
    }

    #[test]
    fn a_run_waits_for_a_cast_it_did_not_start() {
        let mut run = DisenchantRun::default();
        run.start(Filter::ItemId(7), false);
        assert_eq!(
            run.advance(Instant::now(), true, |_| false, |_, _| Some((0xc1, 0, 1))),
            Step::Waiting
        );
    }
}
