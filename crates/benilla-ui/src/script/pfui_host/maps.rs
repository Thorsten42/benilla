//! Read the engine's viewed map; the player's current zone is a separate selection. Ask the host
//! for a unit's zone ([`UnitZoneQuery`]) and a unit's position in view ([`UnitMapPositionQuery`]).
//!
//! Follows ClassicAPI's `map/Area.cpp`, `map/Info.cpp`, `map/MapInfo.cpp`.

use crate::script::live::LiveQuery;

/// What the world map shows, the selection `Map::Area::CurrentViewRow` resolves to a
/// `WorldMapArea` row: the continent `0x84506c`, the zone `0x845070` and the direct area
/// `0x845074` (benilla-re ui/worldmap, "The selection").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewedMap {
    /// The world sheet: continent -1, whose direct-area word is -1, so no row.
    World,
    /// A continent alone, 0-based among the `areaID == 0` rows in file order.
    Continent(usize),
    /// A zone of a continent (0-based), by its `AreaTable` id.
    Zone { continent: usize, area: u32 },
    /// An instance map's `WorldMapArea` row id (continent -2).
    Direct(u32),
}

/// The world map's selection as the VM holds it.
pub fn viewed_map(lua: &mlua::Lua) -> ViewedMap {
    let Some(model) = lua.app_data_ref::<crate::script::Model>() else {
        return ViewedMap::World;
    };
    let map = &model.worldmap;
    if let Some(row) = map.direct_area {
        return ViewedMap::Direct(row);
    }
    let (continent, zone) = map.selection;
    let Some(continent) = continent.checked_sub(1).map(|c| c as usize) else {
        return ViewedMap::World;
    };
    let Some(zone) = zone.checked_sub(1) else {
        return ViewedMap::Continent(continent);
    };
    map.continents
        .get(continent)
        .and_then(|c| c.zones.get(zone as usize))
        .map_or(ViewedMap::Continent(continent), |z| ViewedMap::Zone {
            continent,
            area: z.area_id,
        })
}

/// The `AreaTable` zone id a unit is in, as ClassicAPI's `GetBestMapForUnit` reads it: the
/// player's (`None`), the zone the last commit stored (`0xb4e314`), else a group member's (the
/// guid), its party-stats record's area (`FUN_GROUP_MEMBER_STATS_LOOKUP`, `+0x14`). The answer is
/// `None` for anyone else, and 0 where the engine holds no zone yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnitZoneQuery(pub Option<u64>);

impl LiveQuery for UnitZoneQuery {
    type Answer = Option<u32>;
}

/// The unit `guid`'s world position (x north, y west, z up) and the `Map.dbc` map it is on, read
/// off the object in view as the engine's `GetPosition` virtual does (`Unit::Position::Read`);
/// `None` for a unit not in view. A group member's party-stats record does not count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnitMapPositionQuery(pub u64);

impl LiveQuery for UnitMapPositionQuery {
    type Answer = Option<([f32; 3], u32)>;
}

/// The guid `token` names, as the engine's resolver turns a token into a unit (`0x515940`,
/// `Game::ResolveUnitToken`): `None` for a token naming no one, never an error.
pub fn token_guid(lua: &mlua::Lua, token: &str) -> Option<u64> {
    super::auras::unit_guid(lua, &token.to_ascii_lowercase())
}

/// The player's explored zones, `PLAYER_EXPLORED_ZONES_1`'s 64 words: what the lent host answers
/// now, else what the VM last read.
pub fn explored_zones(lua: &mlua::Lua) -> Vec<u32> {
    if let Some(explored) = crate::script::live::ask(lua, &crate::script::worldmap::MapSetterQuery)
        .and_then(|reads| reads.explored)
    {
        return explored;
    }
    lua.app_data_ref::<crate::script::Model>()
        .map(|model| model.worldmap.explored.clone())
        .unwrap_or_default()
}

/// `MAP_EXPLORATION_UPDATED`, with no payload, once the player's explored zones changed.
pub(crate) fn exploration_changed(lua: &mlua::Lua) {
    if super::installed(lua).unwrap_or(false) {
        super::fire_pfui_event(lua, "MAP_EXPLORATION_UPDATED", Vec::new());
    }
}
