//! The host's half of ClassicAPI's `UnitPosition`
//! ([`benilla_ui::script::pfui_host::unit_position`]): a held unit's world position at the call,
//! the player's from the controller, any other's composed through its parents (a rider on a
//! transport), and the current map, else a group member's party-stats record (ClassicAPI's
//! `Group::MemberStats::Position`: x and y in whole yards, z 0, `AreaTable.dbc`'s map of its
//! area); and `UnitCombatReach`'s reach, from the unit's own fields;
//! and `GetInstanceInfo`'s map, its `Map.dbc` name and type;
//! and the map readers' halves (`benilla_ui::script::pfui_host::maps`): `C_Map.GetBestMapForUnit`'s
//! zone, the player's the last commit stored (`0xb4e314`) and a member's off its party-stats record,
//! and `C_Map.GetPlayerMapPosition`'s position of a unit in view with its map; and a held unit's
//! movement flags, for `IsFalling` and `IsSwimming`.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use benilla_ui::script::pfui_host::interact::{MouseoverObjectQuery, ObjectsInViewQuery};
use benilla_ui::script::pfui_host::maps::{UnitMapPositionQuery, UnitZoneQuery};
use benilla_ui::script::pfui_host::unit_position::{
    ActiveMoverQuery, ClosestCreatureQuery, ClosestGameObjectQuery, CurrentMapQuery, InArenaQuery,
    OnPvpMapQuery, PlayerFacingQuery, PlayerIndoorsQuery, UnitCombatReachQuery, UnitFacingQuery,
    UnitPositionQuery,
};
use benilla_ui::script::pfui_host::units::{MoveFlagsQuery, MOVEFLAG_SWIMMING};

#[derive(SystemParam)]
pub(crate) struct UnitPositionLive<'w, 's> {
    index: Option<Res<'w, crate::net::GuidIndex>>,
    stores: Query<'w, 's, &'static crate::net::ObjectStore>,
    /// Every held object with its guid, for `ClosestUnitPosition`'s walk.
    objects: Query<'w, 's, (&'static crate::net::Guid, &'static crate::net::ObjectStore)>,
    /// A unit's relayed motion, whose orientation `UnitFacing` reads and whose flags `IsFalling`
    /// does, with the mark of a creature that swims.
    motions: Query<
        'w,
        's,
        (
            Option<&'static crate::net::RemoteMotion>,
            Option<&'static Transform>,
            Has<crate::net::CreatureSwimming>,
        ),
    >,
    me: Query<'w, 's, Entity, With<crate::net::SelfPlayer>>,
    /// The active mover (`0xc4da98`), none while control is lost.
    movers: Query<'w, 's, &'static crate::net::Guid, With<crate::net::ActiveMover>>,
    player: Option<Res<'w, crate::player::Player>>,
    transforms: bevy::transform::helper::TransformHelper<'w, 's>,
    map: Option<Res<'w, benilla_world::world_map::CurrentMap>>,
    /// The player's `CWorld::IsEntityOutdoors`, the spell validator's place answer, which
    /// ClassicAPI's `IsIndoors` reads (`FUN_UNIT_IS_OUTDOORS`); optional, so a harness without it
    /// cannot take the whole live-reads family down.
    outdoors: Option<Res<'w, crate::player::PlayerOutdoors>>,
    /// `Map.dbc`, for `GetInstanceInfo`'s map name and type; optional like the rest.
    maps: Option<Res<'w, benilla_assets::MapCatalogRes>>,
    /// The members' party-stats records, for a member out of view.
    group: Option<Res<'w, crate::ui_party::GroupState>>,
    /// `AreaTable.dbc`, for a member record's map.
    areas: Option<Res<'w, crate::area::AreaTableRes>>,
    /// The zone the last commit stored (`0xb4e314`), the player's for `GetBestMapForUnit`.
    zone: Option<Res<'w, crate::area::CommittedZone>>,
    /// The world pick's two slots, for `InteractUnit("mouseover")`.
    hovered: Option<Res<'w, crate::target::Hovered>>,
    hovered_object: Option<Res<'w, crate::target::HoveredObject>>,
}

impl UnitPositionLive<'_, '_> {
    fn position(&self, guid: u64) -> Option<([f32; 3], Option<u32>)> {
        self.in_view(guid).or_else(|| self.member_record(guid))
    }

    /// A member's record: its stored x and y, z 0, and its area's map (`DBC::AreaMap`).
    fn member_record(&self, guid: u64) -> Option<([f32; 3], Option<u32>)> {
        let record = self.group.as_deref()?.as_of_now().member_record(guid)?;
        let (x, y) = record.position.unwrap_or_default();
        let map = record.zone.and_then(|zone| {
            let row = self.areas.as_deref()?.0.get(u32::from(zone))?;
            Some(row.map_id)
        });
        Some(([f32::from(x), f32::from(y), 0.0], map))
    }

    pub(crate) fn in_view(&self, guid: u64) -> Option<([f32; 3], Option<u32>)> {
        let entity = *self.index.as_deref()?.0.get(&guid)?;
        if !self.stores.get(entity).is_ok_and(|s| s.is_unit()) {
            return None;
        }
        let at = if self.me.single().ok() == Some(entity) {
            self.player.as_deref()?.pos
        } else {
            self.transforms
                .compute_global_transform(entity)
                .ok()?
                .translation()
        };
        Some((
            benilla_assets::coords::bevy_to_wow(at),
            Some(self.map.as_deref()?.0),
        ))
    }
}

impl UnitPositionLive<'_, '_> {
    /// A held unit's facing: ours while we move it, the relayed one, else where it stands turned
    /// (as the far-sight camera's unit slot reads it), in `[0, 2π)`.
    pub(crate) fn facing(&self, guid: u64) -> Option<f32> {
        let entity = *self.index.as_deref()?.0.get(&guid)?;
        if !self.stores.get(entity).is_ok_and(|s| s.is_unit()) {
            return None;
        }
        let yaw = if self.me.single().ok() == Some(entity) {
            self.player.as_deref()?.facing()
        } else {
            let (motion, transform, _) = self.motions.get(entity).ok()?;
            match motion {
                Some(motion) => motion.orientation,
                None => transform.map_or(0.0, |t| t.rotation.to_euler(EulerRot::YXZ).0),
            }
        };
        Some(yaw.rem_euclid(std::f32::consts::TAU))
    }

    /// A held unit's `MOVEMENTFLAGS`: ours while we move it, the ones last relayed, and for a
    /// creature, whose flags no packet repeats, the swim flag its water gives it.
    fn move_flags(&self, guid: u64) -> Option<u32> {
        let entity = *self.index.as_deref()?.0.get(&guid)?;
        if !self.stores.get(entity).is_ok_and(|s| s.is_unit()) {
            return None;
        }
        if self.me.single().ok() == Some(entity) {
            return Some(self.player.as_deref()?.move_flags());
        }
        let (motion, _, swims) = self.motions.get(entity).ok()?;
        let relayed = motion.map_or(0, |motion| motion.flags);
        Some(relayed | if swims { MOVEFLAG_SWIMMING } else { 0 })
    }

    /// The visible creature of template `entry` (its GUID's entry bits) nearest the player.
    fn closest_creature(&self, entry: u32) -> Option<([f32; 3], f32)> {
        self.closest_by_entry(0xf130, entry, true)
    }

    /// `Object::ClosestByEntry`: the visible object of GUID type `high` whose GUID packs template
    /// `entry`, nearest the player; a unit when `unit`.
    fn closest_by_entry(&self, high: u64, entry: u32, unit: bool) -> Option<([f32; 3], f32)> {
        if entry == 0 {
            return None;
        }
        let me = self.me.single().ok()?;
        let player = self
            .objects
            .get(me)
            .ok()
            .and_then(|(guid, _)| self.in_view(guid.0))?
            .0;
        let mut best: Option<([f32; 3], f32)> = None;
        for (guid, store) in &self.objects {
            let matches = guid.0 >> 48 == high && ((guid.0 >> 24) & 0xff_ffff) as u32 == entry;
            if !matches || (unit && !store.is_unit()) {
                continue;
            }
            let Some((at, _)) = self.in_view(guid.0) else {
                continue;
            };
            let dist_sq: f32 = (0..3).map(|i| (at[i] - player[i]).powi(2)).sum();
            if best.is_none_or(|(_, d)| dist_sq < d) {
                best = Some((at, dist_sq));
            }
        }
        best.map(|(at, dist_sq)| (at, dist_sq.sqrt()))
    }

    /// The current map is a PvP map: `Map.dbc` instance type 3.
    fn on_pvp_map(&self) -> bool {
        let (Some(map), Some(maps)) = (self.map.as_deref(), self.maps.as_deref()) else {
            return false;
        };
        maps.0.instance_type(map.0) == Some(3)
    }

    /// On a PvP map whose zone carries the arena flag. The DLL tests the subzone, then the zone;
    /// the arena maps' areas are top-level zones with no children, so the zone answers both.
    fn in_arena(&self) -> bool {
        const AREA_FLAG_ARENA: u32 = 0x80;
        self.on_pvp_map()
            && self
                .zone
                .as_deref()
                .and_then(|z| z.0)
                .and_then(|zone| self.areas.as_deref()?.0.get(zone))
                .is_some_and(|row| row.flags & AREA_FLAG_ARENA != 0)
    }

    fn combat_reach(&self, guid: u64) -> Option<f32> {
        let entity = *self.index.as_deref()?.0.get(&guid)?;
        let store = self.stores.get(entity).ok().filter(|s| s.is_unit())?;
        Some(store.0.unit_combat_reach())
    }
}

impl UnitPositionLive<'_, '_> {
    /// The game objects and corpses held, each with its squared distance from the player.
    fn objects_in_view(&self) -> Vec<(u64, f64)> {
        use benilla_protocol::messages::ObjectType;
        let Some(player) = self.player.as_deref().map(|p| p.pos) else {
            return Vec::new();
        };
        let Some(index) = self.index.as_deref() else {
            return Vec::new();
        };
        self.objects
            .iter()
            .filter(|(_, store)| {
                matches!(
                    store.0.object_type(),
                    Some(ObjectType::GameObject | ObjectType::Corpse)
                )
            })
            .filter_map(|(guid, _)| {
                let entity = *index.0.get(&guid.0)?;
                let at = self
                    .transforms
                    .compute_global_transform(entity)
                    .ok()?
                    .translation();
                Some((guid.0, f64::from(at.distance_squared(player))))
            })
            .collect()
    }
}

impl crate::script_calls::live::LiveFamily for UnitPositionLive<'_, '_> {
    fn answer(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
        ask.answer(|q: &UnitPositionQuery| Some(self.position(q.0)))
            || ask.answer(|q: &UnitCombatReachQuery| Some(self.combat_reach(q.0)))
            || ask.answer(|q: &UnitFacingQuery| Some(self.facing(q.0)))
            || ask.answer(|q: &MoveFlagsQuery| Some(self.move_flags(q.0)))
            || ask.answer(|_: &InArenaQuery| Some(self.in_arena()))
            || ask.answer(|_: &OnPvpMapQuery| Some(self.on_pvp_map()))
            || ask.answer(|q: &ClosestCreatureQuery| Some(self.closest_creature(q.0)))
            || ask.answer(|q: &ClosestGameObjectQuery| {
                Some(self.closest_by_entry(0xf110, q.0, false))
            })
            || ask.answer(|_: &ActiveMoverQuery| Some(self.movers.iter().next().map(|g| g.0)))
            || ask.answer(|_: &MouseoverObjectQuery| {
                let (Some(hovered), Some(object)) =
                    (self.hovered.as_deref(), self.hovered_object.as_deref())
                else {
                    return Some(None);
                };
                Some(hovered.mouseover_any(object))
            })
            || ask.answer(|_: &ObjectsInViewQuery| Some(self.objects_in_view()))
            || ask.answer(|_: &PlayerFacingQuery| {
                // The facing is the wire orientation itself (`net::motion::wire_yaw`).
                Some(self.player.as_deref().map(|p| p.facing()))
            })
            || ask.answer(|_: &CurrentMapQuery| {
                Some(self.map.as_deref().map(|map| {
                    let maps = self.maps.as_deref();
                    (
                        map.0,
                        maps.and_then(|m| m.0.name(map.0)).map(str::to_string),
                        maps.and_then(|m| m.0.instance_type(map.0)),
                    )
                }))
            })
            || ask.answer(|q: &UnitZoneQuery| {
                Some(match q.0 {
                    None => Some(self.zone.as_deref().and_then(|z| z.0).unwrap_or(0)),
                    Some(guid) => self
                        .group
                        .as_deref()
                        .and_then(|g| g.as_of_now().member_record(guid))
                        .map(|record| record.zone.map_or(0, u32::from)),
                })
            })
            || ask.answer(|q: &UnitMapPositionQuery| {
                Some(self.in_view(q.0).and_then(|(at, map)| Some((at, map?))))
            })
            || ask.answer(|_: &PlayerIndoorsQuery| {
                Some(
                    self.me
                        .single()
                        .ok()
                        .and(self.outdoors.as_deref())
                        .map(|outdoors| !outdoors.0),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use benilla_formats::{AreaTableCatalog, AreaTableRow};
    use benilla_protocol::messages::{member_status, GroupMemberEntry, PartyMemberStatsInfo};
    use bevy::ecs::system::RunSystemOnce;

    const ME: u64 = 0x10;
    const MEMBER: u64 = 0x1001;
    const ASTRAY: u64 = 0x1002;

    #[test]
    fn a_member_out_of_view_reads_its_party_stats_record() {
        let mut app = App::new();
        app.init_resource::<crate::net::GuidIndex>()
            .init_resource::<crate::ui_party::GroupState>();
        let me = app
            .world_mut()
            .spawn((crate::net::SelfPlayer, crate::net::Guid(ME)))
            .id();
        app.world_mut()
            .resource_mut::<crate::net::GuidIndex>()
            .0
            .insert(ME, me);
        let entry = |guid| GroupMemberEntry {
            name: format!("M{guid:x}"),
            guid,
            status: member_status::ONLINE,
            flags: 0,
        };
        let mut group = app
            .world_mut()
            .resource_mut::<crate::ui_party::GroupState>();
        group.apply_list(0, 0, vec![entry(MEMBER), entry(ASTRAY)], ME, None, Some(ME));
        for (guid, zone) in [(MEMBER, 12), (ASTRAY, 9999)] {
            group.apply_stats(
                guid,
                true,
                PartyMemberStatsInfo {
                    status: Some(member_status::ONLINE),
                    zone: Some(zone),
                    position: Some((-9449, 64)),
                    ..Default::default()
                },
            );
        }
        app.world_mut()
            .insert_resource(crate::area::AreaTableRes(AreaTableCatalog::from_rows(
                vec![(
                    12,
                    AreaTableRow {
                        map_id: 0,
                        zone_id: 0,
                        explore_flag: 0,
                        flags: 0,
                        faction_group_mask: 0,
                        exploration_level: -1,
                        name: "Elwynn Forest".into(),
                    },
                )],
            )));
        let read = app
            .world_mut()
            .run_system_once(|live: UnitPositionLive| {
                [MEMBER, ASTRAY, 0x2000].map(|guid| live.position(guid))
            })
            .unwrap();
        assert_eq!(
            read,
            [
                Some(([-9449.0, 64.0, 0.0], Some(0))),
                Some(([-9449.0, 64.0, 0.0], None)),
                None,
            ],
            "whole yards and z 0; an unknown area has no map; no record, no position"
        );
    }

    /// The player's flags come from the controller, another player's from its last relayed move, and
    /// a creature's swim flag from the mark its water gives it; an object that is no unit and a guid
    /// that is not held have none.
    #[test]
    fn a_units_move_flags_are_its_movers() {
        use crate::creature_anim::move_flags;
        use benilla_protocol::messages::ObjectType;
        const OTHER: u64 = 0x11;
        const MURLOC: u64 = 0xF130_0000_0044_0001;
        const CHEST: u64 = 0xF110_0000_0055_0001;
        let mut app = App::new();
        let unit = |object| {
            // `OBJECT_FIELD_TYPE`'s mask.
            let mask = match object {
                ObjectType::Player => 0x19,
                ObjectType::Unit => 0x9,
                _ => 0x21,
            };
            crate::net::ObjectStore(
                benilla_protocol::ObjectFields::from_pairs(&[(2, mask)]).into_created(object),
            )
        };
        let relayed = crate::net::RemoteMotion {
            wow_pos: [0.0; 3],
            pending: std::collections::VecDeque::new(),
            orientation: 0.0,
            flags: move_flags::FALLING,
            pitch: 0.0,
            speed: 7.0,
            vertical_velocity: 0.0,
            jump_xy_vel: [0.0; 2],
            fall_start: None,
            relay: Default::default(),
            arc: Default::default(),
            last_apply_ms: 0.0,
            last_apply_pos: [0.0; 3],
            fired_at_ms: None,
            body: None,
        };
        let world = app.world_mut();
        let me = (crate::net::SelfPlayer, unit(ObjectType::Player));
        let held = [
            (ME, world.spawn(me).id()),
            (OTHER, world.spawn((unit(ObjectType::Player), relayed)).id()),
            (
                MURLOC,
                world
                    .spawn((unit(ObjectType::Unit), crate::net::CreatureSwimming))
                    .id(),
            ),
            (CHEST, world.spawn(unit(ObjectType::GameObject)).id()),
        ];
        let mut index = crate::net::GuidIndex::default();
        index.0.extend(held);
        world.insert_resource(index);
        world.insert_resource(crate::player::Player::with_move_flags(move_flags::FORWARD));
        let read = world
            .run_system_once(|live: UnitPositionLive| {
                [ME, OTHER, MURLOC, CHEST, 0x2000].map(|guid| live.move_flags(guid))
            })
            .unwrap();
        assert_eq!(
            read,
            [
                Some(move_flags::FORWARD),
                Some(move_flags::FALLING),
                Some(MOVEFLAG_SWIMMING),
                None,
                None,
            ]
        );
    }
}
