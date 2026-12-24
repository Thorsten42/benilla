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
//! - **Its pace:** each frame no channel runs (`processQueues` at the scene's end), a step once
//!   [`STEP_EVERY`] has passed since the last; a cast the client refuses stops the run with
//!   "Disenchant interrupted or failed." (a cast in flight refuses it, so a run does not wait for
//!   the player's).
//! - **Its end:** no item left stops the run with "No more items to disenchant."; any Disenchant
//!   failure, the client's or the server's, stops it silently (`Spell_C_SpellFailedHook`).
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

/// The next step's delay from a step's cast (`gNextDisenchantTimeMs = now + 5000`).
const STEP_EVERY: Duration = Duration::from_secs(5);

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
    /// When the next step may cast.
    next_at: Option<Instant>,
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
        self.next_at = None;
    }

    pub(crate) fn running(&self) -> bool {
        self.filter.is_some()
    }

    pub(crate) fn stop(&mut self) {
        self.filter = None;
        self.next_at = None;
    }

    /// This frame's step (`TryDisenchant` once its time has come): none while a channel runs or
    /// before the time; else the next matching item `next` finds, the next step timed from now,
    /// or the run's end.
    pub(crate) fn advance(
        &mut self,
        now: Instant,
        channeling: bool,
        next: impl Fn(&Filter, bool) -> Option<(u64, i64, u32)>,
    ) -> Step {
        let Some(filter) = self.filter.clone() else {
            return Step::Idle;
        };
        if channeling || self.next_at.is_some_and(|at| now < at) {
            return Step::Waiting;
        }
        match next(&filter, self.include_soulbound) {
            Some((guid, bag, slot)) => {
                self.next_at = Some(now + STEP_EVERY);
                Step::Cast { guid, bag, slot }
            }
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
    channel: Option<Res<'w, crate::spell::ActiveChannel>>,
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
    /// A Disenchant failure since the last frame stops the run silently; then the runs the VM
    /// asked for, then one step, and the chat line it leaves.
    fn drive(&mut self, failed: bool, asks: Vec<(String, bool)>) -> Option<Line> {
        if failed {
            self.run.stop();
        }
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
        let channeling = self
            .channel
            .as_deref()
            .is_some_and(|c| c.current(now).is_some());
        let step = self.run.advance(now, channeling, next);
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
                // `Spell_C_CastSpell` answered false: the cast is not the one in flight.
                if self.ladder.pending.current() != Some(DISENCHANT) {
                    self.run.stop();
                    announce = Some(Line::Stop(CHAT_FAILED));
                }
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
        script.is_some_and(|s| {
            benilla_pfui::nampower::has_disenchant_asks(s.lua())
                || benilla_pfui::nampower::disenchant_failed(s.lua())
        })
    });
    if !asked && !vm.own().run.running() {
        return;
    }
    vm.turn(|script, mut drive| {
        let failed = script
            .as_deref()
            .is_some_and(|s| benilla_pfui::nampower::take_disenchant_failed(s.lua()));
        let asks = script
            .as_deref()
            .map(|s| benilla_pfui::nampower::take_disenchant_asks(s.lua()))
            .unwrap_or_default();
        if let (Some(line), Some(script)) = (drive.drive(failed, asks), script) {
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

    /// A step casts at once, then every 5 s from its cast whatever became of its item, never
    /// while a channel runs; no item left ends the run with its line.
    #[test]
    fn a_run_steps_every_five_seconds_from_each_cast() {
        let t0 = Instant::now();
        let mut run = DisenchantRun::default();
        assert_eq!(run.advance(t0, false, |_, _| None), Step::Idle);
        let items = std::cell::RefCell::new(vec![(0xa1u64, 0i64, 1u32), (0xa2, 0, 2)]);
        let next = |_: &Filter, _: bool| items.borrow().first().copied();
        run.start(Filter::Qualities(vec![2]), false);
        assert_eq!(
            run.advance(t0, true, next),
            Step::Waiting,
            "no step while a channel runs"
        );
        assert_eq!(
            run.advance(t0, false, next),
            Step::Cast {
                guid: 0xa1,
                bag: 0,
                slot: 1
            }
        );
        let early = t0 + STEP_EVERY - Duration::from_millis(1);
        assert_eq!(run.advance(early, false, next), Step::Waiting);
        // The item is still there: the next step casts at it again.
        assert_eq!(
            run.advance(t0 + STEP_EVERY, false, next),
            Step::Cast {
                guid: 0xa1,
                bag: 0,
                slot: 1
            }
        );
        items.borrow_mut().clear();
        assert_eq!(
            run.advance(t0 + STEP_EVERY * 2, false, next),
            Step::Stop(CHAT_NO_MORE)
        );
        assert!(!run.running());
    }
}
