//! Publish attribute-bound frame hovers through the ordinary world hover path.

use benilla_ui::script::{pfui_host::frame_mouseover, UiScript};
use bevy::prelude::*;

pub(crate) fn register(app: &mut App) {
    app.add_systems(
        Update,
        frame_hover
            .in_set(super::TargetUpdate)
            .after(super::hover::update_hover)
            .before(super::hover::update_hovered_object),
    );
    app.add_systems(
        Update,
        swing_ranges
            .in_set(crate::ui_script::UiFeed)
            .run_if(crate::ui_script::ingame_ui_up),
    );
}

/// The ranged attacks a player can make, as pure range probes, in ClassicAPI's order
/// (`combat/SwingRange.cpp`): Auto Shot (bow, gun, thrown, crossbow), Shoot (wand), Throw, Shoot
/// Bow, Shoot Gun, Shoot Crossbow.
const RANGED_ATTACK_SPELLS: [u32; 6] = [75, 5019, 2764, 2480, 7918, 7919];

/// ClassicAPI's `Combat::SwingRange::Evaluate` for the current target, one answer per
/// `Enum.PlayerSwingType`, made where it is asked (the getter at the call, the change watch each
/// frame).
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct SwingRangeLive<'w, 's> {
    selection: Res<'w, super::Selection>,
    relations: super::RelationWorld<'w, 's>,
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
    /// `Spell::Range::PlayerVsUnit` for the ranged leg; `Option`: its targeting inputs are plain
    /// resources a UI-only harness lacks.
    spell_range: Option<crate::pfui::spells::SpellRangeLive<'w, 's>>,
    spells: Option<Res<'w, crate::ui_action::Spells>>,
    actions: Option<Res<'w, crate::ui_action::PlayerActions>>,
    auto_repeat: Option<Res<'w, crate::spell::AutoRepeatActive>>,
    objects: crate::net::Objects<'w, 's>,
    items: Option<Res<'w, crate::items::Items>>,
}

impl SwingRangeLive<'_, '_> {
    /// `None` where the DLL answers no check: no weapon for the type (an off-hand or ranged attack
    /// time of 0), no target, one the player cannot attack (alive, and `CanAttack`), or no ranged
    /// probe; else melee by the server's 2D reach (`Combat::Swing::InMeleeRange`: the two combat
    /// reaches plus 4/3, floored at 5 yd, strictly inside), ranged by the probe spell's range.
    pub(crate) fn evaluate(&self, swing_type: usize) -> Option<bool> {
        let (my_store, my_place) = self.me.single().ok()?;
        let attack_time = match swing_type {
            0 => my_store.0.unit_base_attack_time(0),
            1 => my_store.0.unit_base_attack_time(1),
            _ => my_store.0.unit_ranged_attack_time(),
        };
        if !attack_time.is_some_and(|t| t > 0) {
            return None;
        }
        let (guid, store, place) = self.units.get(self.selection.target?).ok()?;
        let unit = self.relations.unit_of(guid.0, store);
        let rel = self.relations.get();
        if !store.is_unit()
            || !super::scan::attack_target_valid(&rel, self.relations.me().as_ref(), &unit, store)
        {
            return None;
        }
        if swing_type != 2 {
            let reach = super::cursor_mode::melee_reach(store, my_store);
            let d = my_place
                .translation
                .xz()
                .distance_squared(place.translation.xz());
            return Some(d < reach * reach);
        }
        let probe = self.ranged_probe(my_store)?;
        self.spell_range.as_ref()?.player_vs_unit(probe, guid.0)
    }

    /// `RangedProbeSpellId`: the auto-repeat spell in flight; else the first ranged attack the
    /// player knows whose weapon the equipped-item check `0x6e40e0` passes, else the first it
    /// passes; `None` when none passes.
    fn ranged_probe(&self, me: &crate::net::ObjectStore) -> Option<u32> {
        if let Some(active) = self.auto_repeat.as_deref().and_then(|a| a.0) {
            return Some(active);
        }
        let spells = self.spells.as_deref()?;
        let items = self.items.as_deref()?;
        let known = |id: u32| {
            self.actions
                .as_deref()
                .is_some_and(|a| a.spells.contains(&id))
        };
        let mut fallback = None;
        for id in RANGED_ATTACK_SPELLS {
            let Some(def) = spells.catalog.get(id) else {
                continue;
            };
            if !crate::spell::usable::equipped_item_fits(def, me, &self.objects, items) {
                continue;
            }
            if known(id) {
                return Some(id);
            }
            fallback.get_or_insert(id);
        }
        fallback
    }
}

impl crate::script_calls::live::LiveFamily for SwingRangeLive<'_, '_> {
    fn answer(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
        ask.answer(|q: &benilla_pfui::swing_range::SwingRangeQuery| {
            Some(self.evaluate(usize::from(q.0)))
        })
    }
}

/// The change watch of `PLAYER_SWING_RANGE_UPDATE` (ClassicAPI's world tick).
fn swing_ranges(script: Option<NonSend<UiScript>>, live: SwingRangeLive) {
    let Some(script) = script else { return };
    benilla_pfui::swing_range::watch(script.lua(), |t| live.evaluate(t));
}

fn frame_hover(
    script: Option<NonSend<UiScript>>,
    rig: Res<crate::player::CameraControl>,
    selection: Res<super::Selection>,
    mut hover: ParamSet<(crate::ui_unit::UnitTokens, ResMut<super::Hovered>)>,
) {
    if rig.is_looking() {
        return;
    }
    let Some(script) = script else { return };
    let lua = script.lua();
    let token = benilla_ui::script::pfui_host::attributes::hovered_unit(lua)
        .ok()
        .flatten();
    let unit = token.and_then(|token| {
        match benilla_ui::script::pfui_host::units::custom_guid(lua, &token) {
            Some(guid) => guid.and_then(|guid| hover.p0().held(guid)),
            None => hover.p0().resolve(&token, &selection),
        }
    });
    frame_mouseover::frame_unit(lua, unit.map(|(_, guid)| guid));
    let unit = unit.or_else(|| hover.p0().held(frame_mouseover::held(lua)?));
    if let Some((entity, guid)) = unit {
        *hover.p1() = held_hover(guid, Some(entity)).0;
    }
}

/// The unit held as the mouseover, once this frame's own pick had its turn.
pub(crate) fn held_mouseover(
    script: &UiScript,
    unit: &super::Hovered,
    object: &super::HoveredObject,
    over_window: bool,
) -> Option<u64> {
    let pick = if over_window {
        Default::default()
    } else {
        [unit.guid, unit.corpse_guid, object.guid]
    };
    frame_mouseover::world_pick(script.lua(), pick);
    frame_mouseover::held(script.lua())
}

/// The pick a held unit stands for.
pub(crate) fn held_hover(
    guid: u64,
    entity: Option<Entity>,
) -> (super::Hovered, super::HoveredObject) {
    let unit = super::Hovered {
        target: entity,
        guid: Some(guid),
        distance: 0.0,
        ..Default::default()
    };
    let object = super::HoveredObject {
        distance: f32::MAX,
        ..Default::default()
    };
    (unit, object)
}

#[cfg(test)]
mod tests {
    use super::*;
    use benilla_protocol::ObjectFields;

    const SHOOT: u32 = 5019;
    const OTHER_UNIT: u64 = 0x40;

    /// `C_SwingTimer.IsTargetWithinSwingRange` for each swing type, evaluated at the call, with
    /// the target at `place` (Bevy space) and the player's off-hand and ranged attack times.
    fn answers(place: Vec3, off_hand: u32, ranged: u32, targeted: bool) -> Vec<String> {
        let (mut app, _commands) = crate::pfui::test_support::fixture();
        let reach = 1.5_f32.to_bits();
        let mut spells = crate::ui_action::Spells::empty_for_tests();
        spells.catalog = benilla_formats::SpellCatalog::from_displays(
            [(
                SHOOT,
                benilla_formats::SpellDisplay {
                    range_index: 4,
                    equipped_item_class: -1,
                    ..Default::default()
                },
            )]
            .into(),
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
                    (130, reach),
                ])),
                Transform::from_translation(place),
                GlobalTransform::default(),
            ))
            .id();
        world
            .resource_mut::<crate::net::GuidIndex>()
            .0
            .insert(OTHER_UNIT, other);
        // A player as the relations read one (type, PvP flag): with no faction tables it can
        // attack the creature.
        let me = world.resource::<crate::net::GuidIndex>().0[&crate::pfui::test_support::ME];
        world
            .entity_mut(me)
            .insert(crate::net::ObjectStore(ObjectFields::from_pairs(&[
                (2, 0x19),
                (22, 100),
                (46, 0x8),
                (126, 2000),
                (127, off_hand),
                (128, ranged),
                (130, reach),
            ])));
        world.insert_resource(crate::target::Selection {
            target: targeted.then_some(other),
            guid: targeted.then_some(OTHER_UNIT),
            last: None,
            lit: None,
        });
        crate::pfui::test_support::run(
            &mut app,
            "R = {} for i = 0, 2 do R[i + 1] = tostring(C_SwingTimer.IsTargetWithinSwingRange(i)) end",
        );
        app.world()
            .non_send_resource::<UiScript>()
            .eval::<Vec<String>>("return R")
            .unwrap()
    }

    /// ClassicAPI's `Evaluate`: melee by the server's 2D reach (two combat reaches of 1.5 plus
    /// 4/3, floored at 5 yd, strictly inside), so height does not count and 5 yd flat is out; the
    /// ranged leg by its probe spell's range (Shoot, 0-30 yd, unknown but fitting); nil with no
    /// weapon for the type or no target.
    #[test]
    fn swing_ranges_are_evaluated_at_the_call() {
        // 4.5 yd away on the ground, 4 yd above: 6 yd in 3D, in reach in 2D.
        assert_eq!(
            answers(Vec3::new(4.5, 4.0, 0.0), 1800, 2500, true),
            ["true", "true", "true"]
        );
        assert_eq!(
            answers(Vec3::new(5.0, 0.0, 0.0), 1800, 2500, true),
            ["false", "false", "true"],
            "the 5 yd floor is exclusive"
        );
        assert_eq!(
            answers(Vec3::new(0.0, 0.0, 40.0), 0, 2500, true),
            ["false", "nil", "false"],
            "no off-hand weapon; out of Shoot's range"
        );
        assert_eq!(
            answers(Vec3::new(3.0, 0.0, 0.0), 1800, 0, false),
            ["nil", "nil", "nil"],
            "no target"
        );
    }
}
