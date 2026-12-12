//! The host's half of ClassicAPI's `UnitPosition`
//! ([`benilla_ui::script::pfui_host::unit_position`]): a held unit's world position at the call,
//! the player's from the controller, any other's composed through its parents (a rider on a
//! transport), and the current map, else a group member's party-stats record (ClassicAPI's
//! `Group::MemberStats::Position`: x and y in whole yards, z 0, `AreaTable.dbc`'s map of its
//! area); and `UnitCombatReach`'s reach, from the unit's own fields;
//! and `GetInstanceInfo`'s map, its `Map.dbc` name and type;
//! and the map readers' halves (`benilla_ui::script::pfui_host::maps`): `C_Map.GetBestMapForUnit`'s
//! zone, the player's the last commit stored (`0xb4e314`) and a member's off its party-stats record,
//! and `C_Map.GetPlayerMapPosition`'s position of a unit in view with its map.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use benilla_ui::script::pfui_host::maps::{UnitMapPositionQuery, UnitZoneQuery};
use benilla_ui::script::pfui_host::unit_position::{
    ActiveMoverQuery, CurrentMapQuery, PlayerFacingQuery, PlayerIndoorsQuery, UnitCombatReachQuery,
    UnitPositionQuery,
};

#[derive(SystemParam)]
pub(crate) struct UnitPositionLive<'w, 's> {
    index: Option<Res<'w, crate::net::GuidIndex>>,
    stores: Query<'w, 's, &'static crate::net::ObjectStore>,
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

    fn in_view(&self, guid: u64) -> Option<([f32; 3], Option<u32>)> {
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
    fn combat_reach(&self, guid: u64) -> Option<f32> {
        let entity = *self.index.as_deref()?.0.get(&guid)?;
        let store = self.stores.get(entity).ok().filter(|s| s.is_unit())?;
        Some(store.0.unit_combat_reach())
    }
}

impl crate::script_calls::live::LiveFamily for UnitPositionLive<'_, '_> {
    fn answer(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
        ask.answer(|q: &UnitPositionQuery| Some(self.position(q.0)))
            || ask.answer(|q: &UnitCombatReachQuery| Some(self.combat_reach(q.0)))
            || ask.answer(|_: &ActiveMoverQuery| Some(self.movers.iter().next().map(|g| g.0)))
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
}
