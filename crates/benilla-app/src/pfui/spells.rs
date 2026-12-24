//! Reuse the stock algorithms for arbitrary DBC spells, independent of action-bar placement.

use benilla_formats::{RangeTargets, SpellDisplay, SpellRange};
use benilla_pfui::spell::runtime::{self, Cost};
use benilla_ui::script::pfui_host::spell_effective::SpellInRangeQuery;
use benilla_ui::script::UiScript;
use bevy::platform::time::Instant;
use bevy::prelude::*;
use std::{collections::HashMap, sync::Arc};

struct RangeSpell {
    definition: SpellDisplay,
    row: Option<SpellRange>,
}

#[derive(Default)]
struct Memo {
    costs: Option<(u32, u32, u32)>,
    /// The cooldown list's flush counters when the rows were last built.
    cooldowns: Option<(u64, u64, u64)>,
}

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct SpellSnapshots;

pub(super) fn register(app: &mut App) {
    app.configure_sets(
        Update,
        SpellSnapshots
            .in_set(crate::ui_script::UiFeed)
            .after(crate::ui_unit::UnitFeed),
    );
    app.add_systems(Update, feed.in_set(SpellSnapshots));
}

#[allow(clippy::type_complexity)] // Bevy's per-frame spell inputs
fn feed(
    script: Option<NonSend<UiScript>>,
    spells: Option<Res<crate::ui_action::Spells>>,
    actions: Res<crate::ui_action::PlayerActions>,
    cooldowns: Res<crate::spell::Cooldowns>,
    mods: Res<crate::spell::SpellModifiers>,
    clock: Res<crate::ui_script::UiClock>,
    self_q: Query<(&crate::net::ObjectStore, &Transform), With<crate::net::SelfPlayer>>,
    selection: Res<crate::target::Selection>,
    objects: crate::net::Objects,
    positions: Query<(
        &crate::net::Guid,
        Entity,
        &Transform,
        &crate::net::ObjectStore,
    )>,
    range_units: crate::spell::RangeUnits,
    relations: crate::target::RelationWorld,
    // The item cache; `[0xb4b3e4]`, which the usable walk reads; the skill lines the cost finds
    // its level through; `ItemSubClass.dbc`, whose flags the ammo leg reads.
    supplies: (
        Res<crate::items::Items>,
        Option<Res<crate::player::OwnControlLost>>,
        Option<Res<crate::ui_spellbook::SkillLines>>,
        Option<Res<crate::ui_items::ItemSubClasses>>,
        Option<Res<crate::pfui::switches::LayerSwitches>>,
    ),
    mut memo: Local<crate::ui_script::VmMemo<Memo>>,
    mut ranges: Local<crate::ui_script::VmMemo<Option<Arc<HashMap<u32, RangeSpell>>>>>,
) {
    let (Some(script), Some(spells)) = (script, spells) else {
        return;
    };
    // A VM without the extension (a stock interface, pfUI off) has no reader for any of this.
    if !runtime::installed(script.lua()) {
        return;
    }
    let memo = memo.get(&script);
    let ranges = ranges.get(&script);
    let now = Instant::now();
    let me = self_q.single().ok();
    let basis = me.map(|(store, _)| {
        (
            store.0.unit_level().unwrap_or(0),
            store.0.unit_base_mana().unwrap_or(0),
            store.0.unit_base_health().unwrap_or(0),
        )
    });
    if mods.is_changed() || spells.is_changed() || basis != memo.costs {
        let costs = me
            .map(|(store, _)| {
                spells
                    .catalog
                    .iter()
                    .map(|(id, d)| {
                        (
                            id,
                            // Deviation: a cost the cost SpellMod drives below 0 reads 0
                            // (no cost); the DLL casts it to unsigned and shows billions.
                            Cost {
                                kind: d.power_type as i32,
                                amount: u32::try_from(crate::spell::usable::power_cost(
                                    d,
                                    store,
                                    crate::spell::PlayerSkills {
                                        lines: supplies.2.as_deref().map(|s| &s.catalog),
                                        spells: Some(&spells.catalog),
                                        items: Some(&supplies.0),
                                    },
                                    &mods,
                                ))
                                .unwrap_or(0),
                                percent: d.mana_cost_pct,
                            },
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        runtime::set_costs(script.lua(), costs);
        memo.costs = basis;
    }
    // The getter reads the list as of its call wherever a host is lent, so these rows are its
    // list of catalog spells and its answer without a host. They are rebuilt when the list
    // flushes, as the stock interface hears of a change (`0x4b31b0`, `0x4b31c0`, `0x4f93d0`), and
    // never for time alone: the table holds a row per catalog spell. The resource's change tick
    // is no test for a flush: in a live session the list reads as changed on every frame.
    let flushed = (
        cooldowns.generation,
        cooldowns.usable_refreshes,
        cooldowns.bag_flushes,
    );
    if memo.cooldowns != Some(flushed) {
        runtime::set_cooldowns(
            script.lua(),
            spells
                .catalog
                .iter()
                .map(|(id, d)| {
                    (
                        id,
                        cooldowns
                            .info(id, 0, Some(d), now)
                            .ui_triple(clock.anchor, clock.ui_now)
                            .unwrap_or((0, 0, true)),
                    )
                })
                .collect(),
        );
        memo.cooldowns = Some(flushed);
    }
    let carried = me
        .map(|(store, _)| crate::ui_items::stack_counts(&store.0, &objects))
        .unwrap_or_default();
    let (items, own_control, skill_lines, sub_classes, switches) = &supplies;
    let usable = me
        .map(|(store, _)| {
            let context = crate::spell::usable::UsableCtx {
                store,
                target: selection.guid.zip(
                    selection
                        .guid
                        .and_then(|guid| objects.entity(guid))
                        .and_then(|entity| positions.get(entity).ok())
                        .map(|(_, _, _, store)| store),
                ),
                rel: relations.get(),
                cooldowns: &cooldowns,
                spell_mods: &mods,
                control_lost: own_control.as_ref().is_some_and(|c| c.0),
                stacks: &carried,
                skill_lines: skill_lines.as_deref().map(|s| &s.catalog),
                sub_classes: sub_classes.as_deref().map(|s| &s.0),
                auto_unshift: crate::spell::usable::auto_unshift(switches.as_deref(), store),
            };
            actions
                .spells
                .iter()
                .filter_map(|id| {
                    let d = spells.catalog.get(*id)?;
                    Some((
                        *id,
                        crate::spell::usable::spell_usable(
                            *id, d, &spells, &context, &objects, items,
                        ),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    runtime::set_usable(script.lua(), usable);
    if ranges.is_none() || spells.is_changed() {
        // These are exactly the fields min_max_range and the range SpellMod read. Keeping
        // this immutable projection avoids cloning the complete catalog every frame.
        *ranges = Some(Arc::new(
            spells
                .catalog
                .iter()
                .map(|(id, d)| {
                    (
                        id,
                        RangeSpell {
                            row: spells.ranges.get(d.range_index).copied(),
                            definition: SpellDisplay {
                                attributes: d.attributes,
                                attributes_ex3: d.attributes_ex3,
                                spell_family: d.spell_family,
                                spell_family_flags: d.spell_family_flags,
                                ..Default::default()
                            },
                        },
                    )
                })
                .collect(),
        ));
    }
    let query = me.map(|(_, transform)| {
        let caster = range_units.caster();
        let origin = transform.translation;
        let units: HashMap<_, _> = positions
            .iter()
            .filter_map(|(guid, entity, transform, _)| {
                Some((guid.0, (transform.translation, range_units.unit(entity)?)))
            })
            .collect();
        let ranges = ranges.as_ref().expect("range projection").clone();
        let mods = (*mods).clone();
        Box::new(move |id, guid| {
            let spell = ranges.get(&id)?;
            let (position, target) = units.get(&guid)?;
            let targets = RangeTargets {
                target: Some(*target),
                attack_target: None,
            };
            let (min, max) =
                mods.min_max_range(&spell.definition, spell.row.as_ref(), caster, targets)?;
            // `EngineHasRange`: a spell whose range is 0 to 0 (within 2^-22) has no answer.
            if min.abs() < RANGE_EPSILON && max.abs() < RANGE_EPSILON {
                return None;
            }
            let distance = origin.distance_squared(*position);
            Some(distance >= min * min && distance <= max * max)
        }) as runtime::RangeQuery
    });
    runtime::set_range_query(script.lua(), query);
}

/// `EngineHasRange`'s epsilon, 2^-22 (the DLL's `VAR_TWO_POW_MINUS_22`).
const RANGE_EPSILON: f32 = 1.0 / 4_194_304.0;
/// `PLAYER_FLAGS_GHOST`, which `AdmittedTarget` reads through the player's info block.
const PLAYER_FLAGS_GHOST: u32 = 0x10;
/// The effect implicit target `TargetWord` reads as aimed at the pet.
const TARGET_PET: u32 = 5;

/// The host's half of [`SpellInRangeQuery`], ClassicAPI's `Spell::Range::CastVsUnit`
/// (`spell/Range.cpp`): the caster (the player, or the pet bar's unit for a pet-book spell), the
/// engine's `GetMinMaxRange` with no target for `EngineHasRange`, `AdmittedTarget` (the pet for a
/// spell aimed at it, a ghost's corpse, then the tests of the pre-check `0x6e4440`), and the
/// compare `0x6e47b0`.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct SpellRangeLive<'w, 's> {
    targeting: crate::spell::cast_target::CastTargeting<'w, 's>,
    spells: Option<Res<'w, crate::ui_action::Spells>>,
    mods: Option<Res<'w, crate::spell::SpellModifiers>>,
    actions: Option<Res<'w, crate::ui_action::PlayerActions>>,
    pet_bar: Option<Res<'w, crate::ui_pet::PetBar>>,
    objects: Query<'w, 's, (&'static crate::net::Guid, &'static crate::net::ObjectStore)>,
    range_units: crate::spell::RangeUnits<'w, 's>,
}

impl SpellRangeLive<'_, '_> {
    fn in_range(&self, q: &SpellInRangeQuery) -> Option<bool> {
        use crate::spell::range_check::{admits, precheck_mask};
        let spells = self.spells.as_deref()?;
        let mods = self.mods.as_deref()?;
        let def = spells.catalog.get(q.spell)?;
        let row = spells.ranges.get(def.range_index);
        // `Pet()`: the pet bar's guid (`0xb714a0`).
        let pet = self
            .pet_bar
            .as_deref()
            .map(|bar| bar.spells.pet_guid)
            .filter(|&guid| guid != 0);
        // An ID takes the pet when its book holds the spell and the player's does not
        // (`FindSpellbookSlot` searches the player's first).
        let pet_caster = q.pet.unwrap_or_else(|| {
            let in_pet_book = self.pet_bar.as_deref().is_some_and(|bar| {
                bar.spells
                    .spells
                    .iter()
                    .any(|e| e.is_spell() && e.action() == q.spell)
            });
            in_pet_book
                && !self
                    .actions
                    .as_deref()
                    .is_some_and(|a| a.spells.contains(&q.spell))
        });
        let context = |guid: u64| {
            if pet_caster {
                self.targeting.context_for_caster(pet?, Some(guid))
            } else {
                Some(self.targeting.context_at_guid(guid))
            }
        };
        let ctx = context(q.guid)?;
        ctx.rel.self_store?;
        ctx.rel.target_store?;
        // `EngineHasRange`: the bounds with no target, which fold the caster's own target.
        let attack_target = if pet_caster {
            self.range_units.attack_target_of(pet?)
        } else {
            self.range_units.caster_attack_target()
        };
        if !has_range(mods, def, row, ctx.range.caster, attack_target) {
            return None;
        }
        // `AdmittedTarget`: a spell aimed at the pet with no unit word measures to the pet.
        let mut mask = precheck_mask(def);
        let mut guid = q.guid;
        if def.effect_implicit_target_a.contains(&TARGET_PET) && mask & 0x0002 == 0 {
            guid = pet?;
            mask |= 0x0002;
        }
        let mut ctx = if guid == q.guid { ctx } else { context(guid)? };
        // A ghost under the ally-corpse word measures to its corpse, where one is held, with no
        // further test. Bones keep their owner, so each earlier death leaves a pile beside it.
        let ghost = ctx.rel.target_store.is_some_and(|store| {
            store.0.object_type() == Some(benilla_protocol::messages::ObjectType::Player)
                && store.0.player_flags() & PLAYER_FLAGS_GHOST != 0
        });
        let corpse = (mask & 0x8000 != 0 && ghost)
            .then(|| {
                self.objects.iter().find_map(|(g, store)| {
                    (store.0.created_as() == Some(benilla_protocol::messages::ObjectType::Corpse)
                        && store.0.corpse_owner() == Some(guid)
                        && !store.0.corpse_is_bones())
                    .then_some(g.0)
                })
            })
            .flatten();
        if let Some(corpse) = corpse {
            guid = corpse;
            ctx = context(guid)?;
        }
        let is_self = ctx.self_guid == Some(guid);
        if corpse.is_none() && !admits(def, mask, &ctx.rel, is_self) {
            return None;
        }
        // `Compare`: no position on either side answers nil.
        ctx.range.self_pos?;
        ctx.range.target_pos?;
        Some(ctx.range.refusal(def, row, mods).is_none())
    }
}

impl SpellRangeLive<'_, '_> {
    /// The pre-check `0x6e4440` for the player's `spell` on `guid`; `None` without a player.
    #[cfg(feature = "nampower")]
    pub(crate) fn precheck(&self, spell: u32, guid: u64) -> Option<bool> {
        let spells = self.spells.as_deref()?;
        let mods = self.mods.as_deref()?;
        let def = spells.catalog.get(spell)?;
        let guid = match guid {
            0 => self.targeting.selection.guid.unwrap_or(0),
            guid => guid,
        };
        let ctx = self.targeting.context_at_guid(guid);
        ctx.rel.self_store?;
        let is_self = ctx.self_guid == Some(guid);
        Some(crate::spell::range_check::passes_range_precheck(
            def,
            &ctx.rel,
            is_self,
            || {
                let row = spells.ranges.get(def.range_index);
                ctx.range.refusal(def, row, mods).is_none()
            },
        ))
    }

    /// ClassicAPI's `Spell::Range::PlayerVsUnit` (`spell/Range.cpp`): the player's `GetMinMaxRange`
    /// for `EngineHasRange`, then the compare `0x6e47b0` against the unit `guid`, with no
    /// admission. `None` where the DLL answers -1.
    pub(crate) fn player_vs_unit(&self, spell: u32, guid: u64) -> Option<bool> {
        let spells = self.spells.as_deref()?;
        let mods = self.mods.as_deref()?;
        let def = spells.catalog.get(spell)?;
        let row = spells.ranges.get(def.range_index);
        let ctx = self.targeting.context_at_guid(guid);
        ctx.rel.self_store?;
        ctx.rel.target_store?;
        let attack_target = self.range_units.caster_attack_target();
        if !has_range(mods, def, row, ctx.range.caster, attack_target) {
            return None;
        }
        ctx.range.self_pos?;
        ctx.range.target_pos?;
        Some(ctx.range.refusal(def, row, mods).is_none())
    }
}

/// `EngineHasRange`: the bounds with no target (folding the caster's attack target) are not 0 to
/// 0 within 2^-22.
fn has_range(
    mods: &crate::spell::SpellModifiers,
    def: &SpellDisplay,
    row: Option<&SpellRange>,
    caster: benilla_formats::RangeUnit,
    attack_target: Option<benilla_formats::RangeUnit>,
) -> bool {
    let targets = RangeTargets {
        target: None,
        attack_target,
    };
    mods.min_max_range(def, row, caster, targets)
        .is_some_and(|(min, max)| min.abs() >= RANGE_EPSILON || max.abs() >= RANGE_EPSILON)
}

impl crate::script_calls::live::LiveFamily for SpellRangeLive<'_, '_> {
    fn answer(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
        ask.answer(|q: &SpellInRangeQuery| Some(self.in_range(q)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pfui::test_support::{fixture, HEAL};

    fn feeds(world: &World) -> u64 {
        runtime::cooldown_feeds(world.non_send_resource::<UiScript>().lua())
    }

    /// The fixture's spell, as its catalog holds it, with a cooldown of its own.
    fn heal() -> SpellDisplay {
        SpellDisplay {
            start_recovery_category: 133,
            start_recovery_ms: 1500,
            recovery_ms: 30_000,
            ..Default::default()
        }
    }

    /// The rows are built once and again when the list flushes, not on every frame: neither for
    /// a record the two-minute sweep has yet to free (a GCD-only one is its from the cast on),
    /// nor because the resource was taken mutably.
    #[test]
    fn the_cooldown_rows_are_rebuilt_at_a_flush_alone() {
        let (mut app, _commands) = fixture();
        let world = app.world_mut();
        let feed = world.register_system(feed);
        let now = Instant::now();
        world.resource_mut::<crate::spell::Cooldowns>().start_gcd(
            HEAL,
            &heal(),
            now,
            &crate::spell::SpellModifiers::default(),
        );
        assert!(
            world
                .resource::<crate::spell::Cooldowns>()
                .sweep_pending(now),
            "a GCD-only record is the sweep's from the start"
        );

        world.run_system(feed).unwrap();
        let built = feeds(world);
        assert_eq!(built, 1, "the first frame builds the rows");
        for _ in 0..3 {
            // A mutable borrow that writes nothing, as the list's lane takes every frame.
            let _ = &mut *world.resource_mut::<crate::spell::Cooldowns>();
            world.run_system(feed).unwrap();
        }
        assert_eq!(feeds(world), built, "frames with no flush rebuild nothing");

        world.resource_mut::<crate::spell::Cooldowns>().flush();
        world.run_system(feed).unwrap();
        assert_eq!(feeds(world), built + 1, "a flush rebuilds them");
    }

    /// `C_Spell.GetSpellCooldown` reads the list as of the call, so a cooldown started after the
    /// rows were built shows with no rebuild.
    #[test]
    fn the_cooldown_getter_reads_the_list_at_the_call() {
        let (mut app, _commands) = fixture();
        let feed = app.world_mut().register_system(feed);
        app.world_mut().run_system(feed).unwrap();
        let built = feeds(app.world());
        crate::pfui::test_support::run(
            &mut app,
            &format!("cold = C_Spell.GetSpellCooldown({HEAL}).duration"),
        );
        app.world_mut()
            .resource_mut::<crate::spell::Cooldowns>()
            .start_spell(HEAL, &heal(), 0, Instant::now(), None);
        crate::pfui::test_support::run(
            &mut app,
            &format!("running = C_Spell.GetSpellCooldown({HEAL}).duration"),
        );
        let script = app.world().non_send_resource::<UiScript>();
        assert_eq!(
            script.eval::<(f64, f64)>("return cold, running").unwrap(),
            (0.0, 30.0)
        );
        assert_eq!(feeds(app.world()), built, "and no rebuild between");
    }

    /// A spell in the pet's book alone takes the pet's path (`spell/Usable.cpp` `ComputePet`,
    /// `spell/Cooldown.cpp`): usable while the pet can act and its focus covers the cost, short of
    /// power `noMana`, and its cooldown off the pet's list.
    #[test]
    fn a_pet_spell_reads_the_pets_power_and_list() {
        const CLAW: u32 = 16_827;
        const PET: u64 = 0xF140_0000_0000_002A;
        let (mut app, _commands) = fixture();
        let claw = || SpellDisplay {
            name: "Claw".into(),
            power_type: 2,
            mana_cost: 25,
            recovery_ms: 30_000,
            ..Default::default()
        };
        {
            let world = app.world_mut();
            // The fixture's book, with the pet's spell beside it.
            let heal = |id: u32| SpellDisplay {
                name: format!("Heal{id}"),
                start_recovery_category: 133,
                start_recovery_ms: 1500,
                implicit_target_a1: 1,
                ..Default::default()
            };
            world.resource_mut::<crate::ui_action::Spells>().catalog =
                benilla_formats::SpellCatalog::from_displays(
                    [
                        (HEAL, heal(HEAL)),
                        (
                            crate::pfui::test_support::OTHER,
                            heal(crate::pfui::test_support::OTHER),
                        ),
                        (CLAW, claw()),
                    ]
                    .into(),
                );
            let mut bar = crate::ui_pet::PetBar::default();
            bar.spells.pet_guid = PET;
            bar.spells.spells = vec![benilla_protocol::messages::PetActionEntry::from(CLAW)];
            bar.cooldowns
                .start_spell(CLAW, &claw(), 0, Instant::now(), None);
            world.insert_resource(bar);
            let pet = world
                .spawn((
                    crate::net::Guid(PET),
                    crate::net::ObjectStore(benilla_protocol::ObjectFields::from_pairs(&[
                        (12, crate::pfui::test_support::ME as u32),
                        (25, 40),
                    ])),
                    Transform::default(),
                    GlobalTransform::default(),
                ))
                .id();
            world
                .resource_mut::<crate::net::GuidIndex>()
                .0
                .insert(PET, pet);
        }
        crate::pfui::test_support::run(
            &mut app,
            &format!(
                "u1, m1 = C_Spell.IsSpellUsable({CLAW}) \
                 cd = C_Spell.GetSpellCooldown({CLAW}).duration"
            ),
        );
        let script = app.world().non_send_resource::<UiScript>();
        assert_eq!(
            script
                .eval::<(bool, bool, f64)>("return u1, m1, cd")
                .unwrap(),
            (true, false, 30.0)
        );
        // Focus short of the cost: noMana.
        let pet = app.world().resource::<crate::net::GuidIndex>().0[&PET];
        *app.world_mut()
            .get_mut::<crate::net::ObjectStore>(pet)
            .unwrap() = crate::net::ObjectStore(benilla_protocol::ObjectFields::from_pairs(&[
            (12, crate::pfui::test_support::ME as u32),
            (25, 10),
        ]));
        crate::pfui::test_support::run(
            &mut app,
            &format!("u2, m2 = C_Spell.IsSpellUsable({CLAW})"),
        );
        let script = app.world().non_send_resource::<UiScript>();
        assert_eq!(
            script.eval::<(bool, bool)>("return u2, m2").unwrap(),
            (false, true)
        );
    }

    /// `C_Spell.IsSpellInRange` measures only a target the spell can be cast at
    /// (`AdmittedTarget`, the pre-check's relation tests) and answers nil elsewhere, unlike the
    /// action bar's pre-check, which passes such a target: an enemy spell (6) on the unit
    /// compares, a heal (21) over a unit it cannot assist and a spell naming no unit (22) are
    /// nil at any distance, a unit flagged 0x10000 is nil for all, and the player's own heal
    /// compares at distance 0.
    #[test]
    fn is_spell_in_range_measures_only_an_admitted_target() {
        use benilla_protocol::ObjectFields;
        const FIREBALL: u32 = 133;
        const MEND: u32 = 2054;
        const NOVA: u32 = 122;
        const OTHER_UNIT: u64 = 0x40;
        let answers = |x: f32, flags: u32| {
            let (mut app, _commands) = fixture();
            let spell = |target: u32| SpellDisplay {
                range_index: 4,
                effect_implicit_target_a: [target, 0, 0],
                ..Default::default()
            };
            let mut spells = crate::ui_action::Spells::empty_for_tests();
            spells.catalog = benilla_formats::SpellCatalog::from_displays(
                [(FIREBALL, spell(6)), (MEND, spell(21)), (NOVA, spell(22))].into(),
            );
            spells.ranges = benilla_formats::SpellRangeCatalog::from_rows(
                [(
                    4,
                    benilla_formats::SpellRange {
                        min: 0.0,
                        max: 30.0,
                        flags: 0,
                    },
                )]
                .into(),
            );
            app.insert_resource(spells);
            let world = app.world_mut();
            let other = world
                .spawn((
                    crate::net::Guid(OTHER_UNIT),
                    crate::net::ObjectStore(ObjectFields::from_pairs(&[
                        (2, 0x9),
                        (22, 100),
                        (46, flags),
                    ])),
                    Transform::from_xyz(x, 0.0, 0.0),
                    GlobalTransform::default(),
                ))
                .id();
            world
                .resource_mut::<crate::net::GuidIndex>()
                .0
                .insert(OTHER_UNIT, other);
            // A player as the relations read one (type, PvP flag): with no faction tables it
            // can attack the creature and cannot assist it.
            let me = world.resource::<crate::net::GuidIndex>().0[&crate::pfui::test_support::ME];
            world
                .entity_mut(me)
                .insert(crate::net::ObjectStore(ObjectFields::from_pairs(&[
                    (2, 0x19),
                    (22, 100),
                    (46, 0x8),
                ])));
            world.insert_resource(crate::target::Selection {
                target: Some(other),
                guid: Some(OTHER_UNIT),
                last: None,
                lit: None,
            });
            world.non_send_resource_mut::<UiScript>().set_unit_guids(
                &benilla_ui::script::UnitGuids {
                    player: crate::pfui::test_support::ME,
                    target: OTHER_UNIT,
                    ..Default::default()
                },
            );
            crate::pfui::test_support::run(
                &mut app,
                &format!(
                    "R = {{}} for i, id in ipairs({{{FIREBALL}, {MEND}, {NOVA}}}) do \
                     R[i] = tostring(C_Spell.IsSpellInRange(id, 'target')) end \
                     R[4] = tostring(C_Spell.IsSpellInRange({MEND}, 'player')) \
                     R[5] = tostring(C_Spell.IsSpellInRange({FIREBALL}, 'player'))"
                ),
            );
            app.world()
                .non_send_resource::<UiScript>()
                .eval::<Vec<String>>("return R")
                .unwrap()
        };
        assert_eq!(
            answers(20.0, 0),
            ["true", "nil", "nil", "true", "nil"],
            "in range"
        );
        assert_eq!(
            answers(60.0, 0),
            ["false", "nil", "nil", "true", "nil"],
            "far: the enemy compares, the heal does not admit it"
        );
        assert_eq!(
            answers(20.0, 0x0001_0000),
            ["nil", "nil", "nil", "true", "nil"],
            "a unit flagged 0x10000 is never admitted"
        );
    }

    /// A resurrection over a player who released measures to the corpse, not to the ghost
    /// (`AdmittedTarget`), and never to the bones an earlier death left (`Corpse::ByOwner`): the
    /// body decides with the ghost and the bones on the other side of the range. With no body held
    /// the ghost is asked itself, and one the player cannot assist answers nil.
    #[test]
    fn a_ghosts_resurrection_range_is_its_bodys() {
        use benilla_protocol::{messages::ObjectType, ObjectFields};
        const RESURRECTION: u32 = 2006;
        const GHOST: u64 = 0x40;
        // Each corpse as (distance, flags), beside a ghost standing at `ghost`.
        let answer = |ghost: f32, corpses: &[(f32, u32)]| {
            let (mut app, _commands) = fixture();
            let mut spells = crate::ui_action::Spells::empty_for_tests();
            spells.catalog = benilla_formats::SpellCatalog::from_displays(
                [(
                    RESURRECTION,
                    SpellDisplay {
                        range_index: 4,
                        targets: 0x8000,
                        ..Default::default()
                    },
                )]
                .into(),
            );
            spells.ranges = benilla_formats::SpellRangeCatalog::from_rows(
                [(
                    4,
                    SpellRange {
                        min: 0.0,
                        max: 30.0,
                        flags: 0,
                    },
                )]
                .into(),
            );
            app.insert_resource(spells);
            let world = app.world_mut();
            let mut place = |guid: u64, fields: ObjectFields, x: f32| {
                let entity = world
                    .spawn((
                        crate::net::Guid(guid),
                        crate::net::ObjectStore(fields),
                        Transform::from_xyz(x, 0.0, 0.0),
                        GlobalTransform::default(),
                    ))
                    .id();
                world
                    .resource_mut::<crate::net::GuidIndex>()
                    .0
                    .insert(guid, entity);
                entity
            };
            for (i, &(x, flags)) in corpses.iter().enumerate() {
                let corpse = ObjectFields::from_pairs(&[(2, 0x81), (6, GHOST as u32), (35, flags)])
                    .into_created(ObjectType::Corpse);
                place(0xF101_0000_0000_0001 + i as u64, corpse, x);
            }
            let released =
                ObjectFields::from_pairs(&[(2, 0x19), (22, 1), (190, PLAYER_FLAGS_GHOST)]);
            let ghost = place(GHOST, released, ghost);
            world.insert_resource(crate::target::Selection {
                target: Some(ghost),
                guid: Some(GHOST),
                last: None,
                lit: None,
            });
            world.non_send_resource_mut::<UiScript>().set_unit_guids(
                &benilla_ui::script::UnitGuids {
                    player: crate::pfui::test_support::ME,
                    target: GHOST,
                    ..Default::default()
                },
            );
            crate::pfui::test_support::run(
                &mut app,
                &format!("R = tostring(C_Spell.IsSpellInRange({RESURRECTION}, 'target'))"),
            );
            app.world()
                .non_send_resource::<UiScript>()
                .eval::<String>("return R")
                .unwrap()
        };
        const BODY: u32 = 0x4;
        const BONES: u32 = 0x5;
        assert_eq!(answer(200.0, &[(10.0, BODY)]), "true", "the body is near");
        assert_eq!(answer(10.0, &[(200.0, BODY)]), "false", "the body is far");
        assert_eq!(
            answer(200.0, &[(200.0, BONES), (10.0, BODY)]),
            "true",
            "far bones beside a near body"
        );
        assert_eq!(
            answer(10.0, &[(10.0, BONES), (200.0, BODY)]),
            "false",
            "near bones beside a far body"
        );
        assert_eq!(answer(10.0, &[(10.0, BONES)]), "nil", "bones alone");
        assert_eq!(answer(10.0, &[]), "nil", "no corpse held");
    }
}
