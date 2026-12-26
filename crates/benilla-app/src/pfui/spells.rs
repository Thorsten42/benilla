//! The range half of the layer's spell getters: ClassicAPI's measures of a spell against a unit,
//! answered at the call off the live world ([`SpellRangeLive`]). The cost, the cooldown list and
//! the usable walk are the stock getters' own live reads.
//!
//! Follows ClassicAPI's `spell/Range.cpp` and `action/Range.cpp`.

use benilla_formats::{RangeTargets, SpellDisplay, SpellRange};
use benilla_ui::script::pfui_host::spell_effective::{SlotRangeQuery, SpellInRangeQuery};
use bevy::prelude::*;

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
    /// `CheckRecord` (`action/Range.cpp`) against a unit a script names: the pre-check, then the
    /// implicit target's test, for which that unit must be held.
    fn slot_range(&self, q: &SlotRangeQuery) -> Option<bool> {
        let def = self.spells.as_deref()?.catalog.get(q.spell)?;
        if !self.precheck(q.spell, q.guid)? {
            return Some(false);
        }
        let ctx = self.targeting.context_at_guid(q.guid);
        let held = ctx.rel.target_store.is_some_and(|unit| unit.is_unit());
        (crate::spell::range_check::goes_to_a_unit(def) && held).then_some(true)
    }

    /// The pre-check `0x6e4440` for the player's `spell` on `guid`; `None` without a player.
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
            || ask.answer(|q: &SlotRangeQuery| Some(self.slot_range(q)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pfui::test_support::{fixture, HEAL};
    use benilla_ui::script::UiScript;
    use bevy::platform::time::Instant;

    /// The fixture's spell, as its catalog holds it, with a cooldown of its own.
    fn heal() -> SpellDisplay {
        SpellDisplay {
            start_recovery_category: 133,
            start_recovery_ms: 1500,
            recovery_ms: 30_000,
            ..Default::default()
        }
    }

    /// `C_Spell.GetSpellCooldown` reads the list as of the call: a cooldown started since the last
    /// frame shows.
    #[test]
    fn the_cooldown_getter_reads_the_list_at_the_call() {
        let (mut app, _commands) = fixture();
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
        let script = app.world().non_send::<UiScript>();
        assert_eq!(
            script.eval::<(f64, f64)>("return cold, running").unwrap(),
            (0.0, 30.0)
        );
    }

    /// `CheckRecord` (`action/Range.cpp`) on the unit a script names: yes or no for a spell that
    /// goes to a unit, nothing for one that does not or for a unit out of view.
    #[test]
    fn a_slots_range_is_measured_to_the_named_unit() {
        const SIGHT: u32 = 6197;
        const WOLF: u64 = 0xF130_0000_0000_0045;
        let (mut app, _commands) = fixture();
        let world = app.world_mut();
        let mut spells = world.resource_mut::<crate::ui_action::Spells>();
        let row = SpellRange {
            min: 0.0,
            max: 30.0,
            flags: 0,
        };
        spells.ranges = benilla_formats::SpellRangeCatalog::from_rows([(4, row)].into());
        let spell = |target: u32| SpellDisplay {
            range_index: 4,
            effect_implicit_target_a: [target, 0, 0],
            ..Default::default()
        };
        spells.catalog = benilla_formats::SpellCatalog::from_displays(
            [(SIGHT, spell(25)), (HEAL, spell(1))].into(),
        );
        let wolf = world
            .spawn((
                crate::net::Guid(WOLF),
                crate::net::ObjectStore(benilla_protocol::ObjectFields::from_pairs(&[
                    (2, 0x9),
                    (22, 10),
                ])),
                Transform::from_xyz(10.0, 0.0, 0.0),
                GlobalTransform::default(),
            ))
            .id();
        world
            .resource_mut::<crate::net::GuidIndex>()
            .0
            .insert(WOLF, wolf);
        let ask = |app: &mut App, spell: u32, guid: u64| -> Option<bool> {
            crate::script_calls::with_hosted_vm(app.world_mut(), |script| {
                let lua = script.expect("a VM").lua();
                benilla_ui::script::live::ask(lua, &SlotRangeQuery { spell, guid }).flatten()
            })
        };
        assert_eq!(ask(&mut app, SIGHT, WOLF), Some(true));
        assert_eq!(ask(&mut app, HEAL, WOLF), None);
        assert_eq!(ask(&mut app, SIGHT, WOLF + 1), None);
        app.world_mut()
            .get_mut::<Transform>(wolf)
            .unwrap()
            .translation
            .x = 60.0;
        assert_eq!(ask(&mut app, SIGHT, WOLF), Some(false));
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
        let script = app.world().non_send::<UiScript>();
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
        let script = app.world().non_send::<UiScript>();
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
            world
                .non_send_mut::<UiScript>()
                .set_unit_guids(&benilla_ui::script::UnitGuids {
                    player: crate::pfui::test_support::ME,
                    target: OTHER_UNIT,
                    ..Default::default()
                });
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
                .non_send::<UiScript>()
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
            world
                .non_send_mut::<UiScript>()
                .set_unit_guids(&benilla_ui::script::UnitGuids {
                    player: crate::pfui::test_support::ME,
                    target: GHOST,
                    ..Default::default()
                });
            crate::pfui::test_support::run(
                &mut app,
                &format!("R = tostring(C_Spell.IsSpellInRange({RESURRECTION}, 'target'))"),
            );
            app.world()
                .non_send::<UiScript>()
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
