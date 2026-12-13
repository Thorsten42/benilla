//! The host's half of the spell getters' live facts
//! ([`benilla_ui::script::pfui_host::spell_state`]): a spell's engine range and modified radius,
//! the reactive gates, the derived healing bonus and the control-loss exemption scans, each read
//! off the active player as the call runs.
//!
//! Follows ClassicAPI's `spell/HasRange.cpp`, `spell/Radius.cpp`, `spell/Reactive.cpp`,
//! `spell/BonusDamage.cpp`, `lossofcontrol/Info.cpp`.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use benilla_ui::script::live::LiveAsk;
use benilla_ui::script::pfui_host::spell_state::{
    BonusHealingQuery, CarriedItemsQuery, ControlArm, ControlExemptQuery, ItemConsumableQuery,
    ItemDataQuery, ItemDataValue, ItemStatsQuery, ReactiveQuery, SpellReach, SpellReachQuery,
    TempEnchant, TempEnchantQuery, TrainerProductQuery,
};

use super::stat_accum::{healing_auras, StatAccum, StatTables, HEALING};
use crate::target::RelUnit;

/// The float the engine's range test compares each bound with: 2^-22.
const HAS_RANGE_BOUND: f32 = f32::from_bits(0x3480_0000);
/// `AttributesEx` bits that make a spell a finisher.
const ATTR_EX_REQ_COMBO_POINTS: u32 = 0x0050_0000;
/// The two implicit targets the reactive target leg forks on.
const TARGET_UNIT_ENEMY: u32 = 6;
const TARGET_UNIT_FRIEND: u32 = 21;
/// The 19 worn slots.
const WORN_SLOTS: u8 = 19;

/// What the spell getters' live facts read as they run.
#[derive(SystemParam)]
pub(crate) struct SpellStateLive<'w, 's> {
    spells: Option<Res<'w, crate::ui_action::Spells>>,
    actions: Option<Res<'w, crate::ui_action::PlayerActions>>,
    mods: Option<Res<'w, crate::spell::SpellModifiers>>,
    range_units: crate::spell::RangeUnits<'w, 's>,
    selection: Option<Res<'w, crate::target::Selection>>,
    relations: crate::target::RelationWorld<'w, 's>,
    objects: crate::net::Objects<'w, 's>,
    me: Query<
        'w,
        's,
        (&'static crate::net::Guid, &'static crate::net::ObjectStore),
        With<crate::net::SelfPlayer>,
    >,
    items: Option<Res<'w, crate::items::Items>>,
    enchants: Option<Res<'w, crate::items::Enchants>>,
    random_properties: Option<Res<'w, crate::items::RandomProperties>>,
    item_sets: Option<Res<'w, crate::ui_items::ItemSets>>,
}

impl SpellStateLive<'_, '_> {
    /// The active player's guid and store.
    fn me(&self) -> Option<(u64, &crate::net::ObjectStore)> {
        let (guid, store) = self.me.iter().next()?;
        Some((guid.0, store))
    }

    /// `SpellIDHasRange` and `GetSpellRadius`'s modified value for `id`.
    fn reach(&self, id: u32) -> Option<SpellReach> {
        let spells = self.spells.as_deref()?;
        let d = spells.catalog.get(id)?;
        let mods = self.mods.as_deref()?;
        // The engine's bounds with no target: the caster's attack target's reach folds in. With
        // no player held, both bounds are 0, which reads as rangeless.
        let has_range = self.me().is_some()
            && mods
                .min_max_range(
                    d,
                    spells.ranges.get(d.range_index),
                    self.range_units.caster(),
                    benilla_formats::RangeTargets {
                        target: None,
                        attack_target: self.range_units.caster_attack_target(),
                    },
                )
                .is_some_and(|(min, max)| {
                    min.abs() >= HAS_RANGE_BOUND || max.abs() >= HAS_RANGE_BOUND
                });
        let radius = d
            .effect_radius_index
            .iter()
            .filter_map(|&i| spells.radii.get(i).map(|r| r.radius))
            .fold(None, |best: Option<f32>, r| {
                Some(best.map_or(r, |b| b.max(r)))
            })
            .map(|base| mods.apply_float(d, crate::spell::OP_RADIUS, base));
        Some(SpellReach { has_range, radius })
    }

    /// `IsSpellReactiveReady`'s three gates for `id`, and the combo holder for a finisher.
    fn reactive(&self, id: u32) -> (bool, Option<u64>) {
        let (Some(spells), Some((me, store))) = (self.spells.as_deref(), self.me()) else {
            return (false, None);
        };
        let Some(d) = spells.catalog.get(id) else {
            return (false, None);
        };
        let mut holder = None;
        if d.attributes_ex & ATTR_EX_REQ_COMBO_POINTS != 0 {
            if store.0.player_combo_points().unwrap_or(0) == 0 {
                return (false, None);
            }
            holder = Some(store.0.player_combo_target());
        }
        let has_state = |s: &crate::net::ObjectStore, state: u32| {
            s.0.unit_aura_state() & 1u32.wrapping_shl(state - 1) != 0
        };
        if d.caster_aura_state != 0 && !has_state(store, d.caster_aura_state) {
            return (false, holder);
        }
        if d.target_aura_state != 0 {
            let target = self
                .selection
                .as_deref()
                .and_then(|s| s.guid)
                .and_then(|g| Some((g, self.objects.store(g)?)))
                .filter(|(_, s)| crate::pfui::line_of_sight::is_unit(s));
            let Some((guid, target)) = target else {
                return (false, holder);
            };
            if !has_state(target, d.target_aura_state) {
                return (false, holder);
            }
            let rel = self.relations.get();
            let (caster, target) = (RelUnit::of(me, store), RelUnit::of(guid, target));
            let refused = match d.effect_implicit_target_a[0] {
                TARGET_UNIT_ENEMY => !rel.can_attack(&caster, &target),
                TARGET_UNIT_FRIEND => !rel.can_assist(&caster, &target),
                _ => false,
            };
            if refused {
                return (false, holder);
            }
        }
        (true, holder)
    }

    /// `GetSpellBonusHealing`'s sum as it stands.
    fn bonus_healing(&self) -> i64 {
        let (Some(spells), Some((_, store))) = (self.spells.as_deref(), self.me()) else {
            return 0;
        };
        let tables = StatTables {
            spells: &spells.catalog,
            enchants: self.enchants.as_deref().map(|e| &e.0),
            random_properties: self.random_properties.as_deref().map(|p| &p.catalog),
        };
        let mut total = 0;
        // The worn items' flat healing: record, equip spells, suffix and the two applied
        // enchants. Each record is read as cached; an item whose record has not arrived adds
        // nothing, as the DLL's peek finds none.
        let mut sets: Vec<(u32, u32)> = Vec::new();
        for slot in 0..WORN_SLOTS {
            let Some(item) = store
                .0
                .player_inv_slot(slot)
                .filter(|&g| g != 0)
                .and_then(|g| self.objects.object(g))
            else {
                continue;
            };
            let mut accum = StatAccum::default();
            let info = item.object_entry().and_then(|entry| {
                self.items
                    .as_deref()?
                    .template(entry, 0, crate::query_cache::Ask::Read)
            });
            if let Some(info) = info {
                accum.record(info, tables);
                if info.item_set != 0 {
                    match sets.iter_mut().find(|(set, _)| *set == info.item_set) {
                        Some((_, count)) => *count += 1,
                        None => sets.push((info.item_set, 1)),
                    }
                }
            }
            accum.random_suffix(item.item_random_properties_id() as i32, tables);
            for enchant_slot in 0..2 {
                let id = item.item_enchant(enchant_slot).unwrap_or(0);
                accum.enchant(id.unsigned_abs(), tables);
            }
            total += accum.value(HEALING);
        }
        let spirit = i64::from(store.0.unit_stat(4).unwrap_or(0) as i32);
        let armor = i64::from(store.0.unit_resistance(0).unwrap_or(0));
        let auras = |id: u32, passive_only: bool| {
            spells
                .catalog
                .get(id)
                .map_or(0, |d| healing_auras(d, spirit, armor, passive_only))
        };
        // The set bonuses the worn members have earned.
        if let Some(item_sets) = self.item_sets.as_deref() {
            for (set, count) in sets {
                let Some(info) = item_sets.0.set(set) else {
                    continue;
                };
                for &(needed, spell) in &info.bonuses {
                    if spell != 0 && needed <= count {
                        total += auras(spell, false);
                    }
                }
            }
        }
        // The player's auras, then the known passive spells.
        total += store
            .0
            .unit_aura_ids()
            .filter(|&id| id != 0)
            .map(|id| auras(id, false))
            .sum::<i64>();
        if let Some(actions) = self.actions.as_deref() {
            total += actions
                .spells
                .iter()
                .map(|&id| auras(id, true))
                .sum::<i64>();
        }
        total
    }

    /// Whether `arm`'s scan exempts spell `id` for the active player.
    fn control_exempt(&self, id: u32, arm: ControlArm) -> bool {
        let (Some(spells), Some((_, store))) = (self.spells.as_deref(), self.me()) else {
            return false;
        };
        let Some(cast) = spells.catalog.get(id) else {
            return false;
        };
        arm.aura_types().iter().any(|&ty| {
            benilla_formats::cc_exemption(cast, store.0.unit_aura_ids(), ty, |a| {
                spells.catalog.get(a)
            })
            .exempt
        })
    }

    /// The temporary enchant of item object `guid`: its id, charges, whether its duration field is
    /// set, and its deadline cell's time left.
    fn temp_enchant(&self, guid: u64) -> Option<TempEnchant> {
        const TEMP: u8 = 1;
        let object = self.objects.object(guid)?;
        let id = u32::try_from(object.item_enchant(TEMP)?).ok()?;
        let remaining_ms = self
            .objects
            .countdowns(guid)
            .and_then(|c| c.enchant_deadline_ms(u32::from(TEMP)))
            .unwrap_or(0);
        Some(TempEnchant {
            id,
            charges: object.item_enchant_charges(TEMP),
            expires: object.item_enchant_duration(TEMP) != 0,
            remaining_ms,
        })
    }

    /// The player list's items in slots 0-68, with a container's contents.
    fn carried_items(&self) -> Vec<(u8, u32, Option<Vec<u32>>)> {
        const LAST_BANK_BAG_SLOT: u8 = 68;
        let Some((_, store)) = self.me() else {
            return Vec::new();
        };
        let entry_of = |guid: u64| {
            self.objects
                .object(guid)
                .and_then(|o| o.object_entry())
                .filter(|e| *e != 0)
        };
        (0..=LAST_BANK_BAG_SLOT)
            .filter_map(|slot0| {
                let fields = &store.0;
                let guid = match slot0 {
                    0..=22 => fields.player_inv_slot(slot0),
                    23..=38 => fields.player_pack_slot(slot0 - 23),
                    39..=62 => fields.player_bank_slot(slot0 - 39),
                    _ => fields.player_bank_bag_slot(slot0 - 63),
                }
                .filter(|g| *g != 0)?;
                let object = self.objects.object(guid)?;
                let entry = object.object_entry().unwrap_or(0);
                let contents = object.container_num_slots().map(|n| {
                    (0..n.min(36) as u8)
                        .filter_map(|i| object.container_slot(i).filter(|g| *g != 0))
                        .filter_map(entry_of)
                        .collect()
                });
                Some((slot0, entry, contents))
            })
            .collect()
    }

    /// The record of `entry` as `GetItemData` lists it, raw fields only.
    fn item_data(&self, entry: u32) -> Option<Vec<(&'static str, ItemDataValue)>> {
        use ItemDataValue::{Flag, List, Map, Number, Spells, Text};
        const FLAG_CONJURED: u32 = 0x2;
        const FLAG_LOOTABLE: u32 = 0x4;
        const FLAG_WRAPPER: u32 = 0x200;
        let info = self
            .items
            .as_deref()?
            .template(entry, 0, crate::query_cache::Ask::Read)?;
        let n = |v: u32| Number(f64::from(v));
        let i = |v: i32| Number(f64::from(v));
        let mut out = vec![
            ("itemID", n(entry)),
            ("name", Text(info.name.clone())),
            ("displayInfoID", n(info.display_info_id)),
            ("quality", n(info.quality)),
            ("classID", n(info.class)),
            ("subclassID", n(info.subclass)),
            ("inventoryType", n(info.inventory_type)),
            ("bindType", n(info.bonding)),
            ("flags", n(info.flags)),
            ("isConjured", Flag(info.flags & FLAG_CONJURED != 0)),
            ("isOpenable", Flag(info.flags & FLAG_LOOTABLE != 0)),
            ("isLootable", Flag(info.flags & FLAG_LOOTABLE != 0)),
            ("isWrapper", Flag(info.flags & FLAG_WRAPPER != 0)),
            ("maxStackSize", n(info.stackable)),
            ("maxCount", n(info.max_count)),
            ("containerSlots", n(info.container_slots)),
            ("buyPrice", n(info.buy_price)),
            ("sellPrice", n(info.sell_price)),
            ("itemLevel", n(info.item_level)),
            ("requiredLevel", n(info.required_level)),
            ("requiredSkill", n(info.required_skill)),
            ("requiredSkillRank", n(info.required_skill_rank)),
            ("requiredSpell", n(info.required_spell)),
            ("requiredHonorRank", n(info.required_honor_rank)),
            ("requiredCityRank", n(info.required_city_rank)),
            ("requiredFaction", n(info.required_rep_faction)),
            ("requiredFactionRank", n(info.required_rep_rank)),
            ("allowableClass", i(info.allowable_class)),
            ("allowableRace", i(info.allowable_race)),
            ("armor", n(info.armor)),
            ("block", n(info.block)),
            ("maxDurability", n(info.max_durability)),
            (
                "stats",
                Map(info
                    .stats
                    .iter()
                    .filter(|&&(ty, value)| ty != 0 || value != 0)
                    .map(|&(ty, value)| (f64::from(ty), f64::from(value)))
                    .collect()),
            ),
            ("resistanceHoly", i(info.resistances[0])),
            ("resistanceFire", i(info.resistances[1])),
            ("resistanceNature", i(info.resistances[2])),
            ("resistanceFrost", i(info.resistances[3])),
            ("resistanceShadow", i(info.resistances[4])),
            ("resistanceArcane", i(info.resistances[5])),
            ("delay", n(info.delay_ms)),
            ("ammoType", n(info.ammo_type)),
            ("rangedModRange", Number(f64::from(info.ranged_mod_range))),
            (
                "spells",
                Spells(
                    info.spells
                        .iter()
                        .filter(|b| b.spell_id != 0)
                        .map(|b| {
                            [
                                f64::from(b.spell_id),
                                f64::from(b.trigger),
                                f64::from(b.charges),
                                f64::from(b.cooldown_ms),
                                f64::from(b.category),
                                f64::from(b.category_cooldown_ms),
                            ]
                        })
                        .collect(),
                ),
            ),
            ("lockID", n(info.lock_id)),
            ("itemSet", n(info.item_set)),
            ("pageText", n(info.page_text)),
            ("pageMaterial", n(info.page_material)),
            ("languageID", n(info.language_id)),
            ("startQuest", n(info.start_quest)),
            ("material", n(info.material)),
            ("sheath", n(info.sheath)),
            ("randomProperty", n(info.random_property)),
            ("area", n(info.area)),
            ("map", n(info.map)),
        ];
        if !info.description.is_empty() {
            out.push(("description", Text(info.description.clone())));
        }
        // The five damage slots, an empty one zero.
        let slot = |k: usize| info.damages.get(k);
        out.push((
            "damageMin",
            List(
                (0..5)
                    .map(|k| slot(k).map_or(0.0, |d| f64::from(d.min)))
                    .collect(),
            ),
        ));
        out.push((
            "damageMax",
            List(
                (0..5)
                    .map(|k| slot(k).map_or(0.0, |d| f64::from(d.max)))
                    .collect(),
            ),
        ));
        out.push((
            "damageType",
            List(
                (0..5)
                    .map(|k| slot(k).map_or(0.0, |d| f64::from(d.school)))
                    .collect(),
            ),
        ));
        Some(out)
    }

    /// `GetItemStats`' sum of `a` (entry, suffix), less `b`'s when given.
    fn item_stats(
        &self,
        a: (u32, i32),
        b: Option<(u32, i32)>,
    ) -> Option<(Vec<(&'static str, i64)>, f64)> {
        let spells = self.spells.as_deref()?;
        let items = self.items.as_deref()?;
        let tables = StatTables {
            spells: &spells.catalog,
            enchants: self.enchants.as_deref().map(|e| &e.0),
            random_properties: self.random_properties.as_deref().map(|p| &p.catalog),
        };
        let sum = |(entry, suffix): (u32, i32)| {
            let info = items.template(entry, 0, crate::query_cache::Ask::Read)?;
            let mut accum = StatAccum::default();
            accum.record(info, tables);
            accum.random_suffix(suffix, tables);
            Some((accum, super::stat_accum::dps(info)))
        };
        let (mut accum, mut dps) = sum(a)?;
        if let Some(b) = b {
            let (other, other_dps) = sum(b)?;
            accum.subtract(&other);
            dps -= other_dps;
        }
        Some((accum.nonzero().collect(), dps))
    }

    /// `IsConsumable`: ammo or a thrown weapon, or an on-use block whose spell row exists and
    /// spends charges or takes reagents; `None` while the record is not cached.
    fn consumable(&self, entry: u32) -> Option<bool> {
        let info = self
            .items
            .as_deref()?
            .template(entry, 0, crate::query_cache::Ask::Read)?;
        const INVTYPE_AMMO: u32 = 24;
        const INVTYPE_THROWN: u32 = 25;
        if matches!(info.inventory_type, INVTYPE_AMMO | INVTYPE_THROWN) {
            return Some(true);
        }
        let catalog = self.spells.as_deref().map(|s| &s.catalog);
        Some(info.spells.iter().any(|block| {
            block.spell_id != 0
                && block.trigger == 0
                && catalog
                    .and_then(|c| c.get(block.spell_id))
                    .is_some_and(|d| {
                        block.charges < 0
                            || d.reagents.iter().any(|&(id, count)| id != 0 && count > 0)
                    })
        }))
    }

    /// The item the recipe wire spell `wire` teaches makes: the first learn effect's spell
    /// (`LEARN_SPELL` 36 or `LEARN_PET_SPELL` 57; only the first counts), whose effect 0 is
    /// `CREATE_ITEM` (24) with an item.
    fn trainer_product(&self, wire: u32) -> Option<u32> {
        let catalog = &self.spells.as_deref()?.catalog;
        let wire = catalog.get(wire)?;
        let slot = (0..3).find(|&i| matches!(wire.effects[i], 36 | 57))?;
        let recipe = catalog.get(wire.effect_trigger_spell[slot])?;
        (recipe.effects[0] == 24 && recipe.effect_item_type[0] != 0)
            .then_some(recipe.effect_item_type[0])
    }
}

impl crate::script_calls::live::LiveFamily for SpellStateLive<'_, '_> {
    fn answer(&mut self, ask: &mut LiveAsk<'_>) -> bool {
        ask.answer(|q: &TempEnchantQuery| Some(self.temp_enchant(q.0)))
            || ask.answer(|q: &ItemStatsQuery| Some(self.item_stats(q.0, q.1)))
            || ask.answer(|q: &ItemDataQuery| Some(self.item_data(q.0)))
            || ask.answer(|_: &CarriedItemsQuery| Some(self.carried_items()))
            || ask.answer(|q: &ItemConsumableQuery| Some(self.consumable(q.0)))
            || ask.answer(|q: &TrainerProductQuery| Some(self.trainer_product(q.0)))
            || ask.answer(|q: &SpellReachQuery| Some(self.reach(q.0)))
            || ask.answer(|q: &ReactiveQuery| Some(self.reactive(q.0)))
            || ask.answer(|_: &BonusHealingQuery| Some(self.bonus_healing()))
            || ask.answer(|q: &ControlExemptQuery| Some(self.control_exempt(q.spell, q.arm)))
    }
}
