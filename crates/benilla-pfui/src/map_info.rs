//! ClassicAPI's `C_Map` readers of the map tree and its coordinates, over the map catalog
//! ([`crate::maps`]): the area names, the area triggers, a unit's zone, the map tree (world,
//! continents and instance maps, zones) with its art, the world-to-map transforms and a zone's
//! size in yards. A `uiMapID` is an `AreaTable` zone id, a negative `-(WorldMapArea row)` for a
//! continent or an instance map, or 947 for the world; a position crosses as a copy of the
//! caller's `Vector2DMixin`.
//!
//! Follows ClassicAPI's `map/Areas.cpp`, `map/AreaTriggers.cpp`, `map/Info.cpp`,
//! `map/MapInfo.cpp`, `map/Coordinates.cpp`, `map/WorldSize.cpp`.

use mlua::{Lua, MultiValue, Table, Value};

use crate::maps::{
    number_arg, read_vector, vector, Catalog, Names, CANVAS, TILE_SIZE, WORLD_UI_MAP_ID,
};
use benilla_ui::script::live::ask;
use benilla_ui::script::pfui_host::maps::{token_guid, UnitMapPositionQuery, UnitZoneQuery};

/// `Enum.UIMapType`'s values the tree produces.
const MAP_TYPE_WORLD: i64 = 1;
const MAP_TYPE_CONTINENT: i64 = 2;
const MAP_TYPE_ZONE: i64 = 3;
const MAP_TYPE_DUNGEON: i64 = 4;

/// `Enum.UIMapType`'s last value, Orphan; 1.12 has no maps of the types 0, 5 and 6.
const MAP_TYPE_MAX: u32 = 6;

/// The world view's art folder and name (`Interface\WorldMap\World\World1..12`).
const WORLD_DIR: &str = "World";

/// A map's background, `NUM_WORLDMAP_DETAIL_TILES`.
const DETAIL_TILES: u32 = 12;

/// `static_cast<int>(lua_tonumber)` of a numeric argument.
fn int_arg(lua: &Lua, value: &Value) -> Option<i64> {
    number_arg(lua, value).map(|n| n as i32 as i64)
}

fn catalog(lua: &Lua) -> mlua::AppDataRef<'_, Catalog> {
    lua.app_data_ref::<Catalog>().expect("map catalog")
}

fn names(lua: &Lua) -> mlua::AppDataRef<'_, Names> {
    lua.app_data_ref::<Names>().expect("map names")
}

/// `Map::Instance::IsDungeonOrRaid` of a map: its `Map.dbc` `InstanceType` is 1 or 2.
pub(crate) fn is_dungeon_or_raid(lua: &Lua, map: i32) -> bool {
    u32::try_from(map)
        .ok()
        .and_then(|map| catalog(lua).map_types.get(&map).copied())
        .is_some_and(|kind| matches!(kind, 1 | 2))
}

/// A map's name, its `Enum.UIMapType` and its parent's id.
struct Details {
    name: Option<String>,
    kind: i64,
    parent: i64,
}

/// `ReadDetails`: the details of a `uiMapID`, `None` when it names no map. A zone is parented to
/// its map's continent row; a continent (an `areaID == 0` row of an open-world map) to the world;
/// an instance map is a dungeon with no parent; a stray zero-rect row names none.
fn details(catalog: &Catalog, names: &Names, id: i64) -> Option<Details> {
    let (name, kind, parent) = if id == WORLD_UI_MAP_ID {
        (Some(WORLD_DIR.to_owned()), MAP_TYPE_WORLD, 0)
    } else {
        let row_id = catalog.row_for_ui_map(id)?;
        let row = catalog.row(row_id).expect("a resolved row");
        if id > 0 {
            let parent = catalog.continent_row(row.map).map_or(0, |c| -i64::from(c));
            (
                names.area(id as u32).map(str::to_owned),
                MAP_TYPE_ZONE,
                parent,
            )
        } else {
            if catalog.is_stray(row_id, row.map) {
                return None;
            }
            // A custom map with no `Map.dbc` row takes the row's own name.
            let name = names.map(row.map).unwrap_or(&row.name).to_owned();
            if catalog.map_type(row.map) == 0 {
                (Some(name), MAP_TYPE_CONTINENT, WORLD_UI_MAP_ID)
            } else {
                (Some(name), MAP_TYPE_DUNGEON, 0)
            }
        }
    };
    Some(Details { name, kind, parent })
}

/// `PushDetails`: a map's `UiMapDetails`.
fn details_table(lua: &Lua, id: i64, details: Details) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    table.set("mapID", id)?;
    table.set("name", details.name.unwrap_or_default())?;
    table.set("mapType", details.kind)?;
    table.set("parentMapID", details.parent)?;
    table.set("flags", 0)?;
    Ok(table)
}

/// `PushMapInfo`: the `UiMapDetails` of a `uiMapID`, `None` when it names no map.
fn map_info(lua: &Lua, catalog: &Catalog, names: &Names, id: i64) -> mlua::Result<Option<Table>> {
    details(catalog, names, id)
        .map(|details| details_table(lua, id, details))
        .transpose()
}

/// The art folder of a `uiMapID`: the world's, else its row's name.
fn map_dir(catalog: &Catalog, id: i64) -> Option<String> {
    if id == WORLD_UI_MAP_ID {
        return Some(WORLD_DIR.to_owned());
    }
    let row = catalog.row_for_ui_map(id)?;
    catalog.row(row).map(|row| row.name.clone())
}

/// Background tile `n`'s path in `dir`, with no extension, as `SetTexture` takes it.
fn tile_path(dir: &str, n: u32) -> String {
    format!("Interface\\WorldMap\\{dir}\\{dir}{n}")
}

/// `DirHasArt`: the folder ships its first background tile.
fn has_art(catalog: &Catalog, dir: Option<&str>) -> bool {
    match (dir, &catalog.files) {
        (Some(dir), Some(files)) if !dir.is_empty() => {
            files.exists(&format!("{}.blp", tile_path(dir, 1)))
        }
        _ => false,
    }
}

/// Whether a projected 0..1 position lands on the map.
fn on_map(px: f64, py: f64) -> bool {
    (0.0..=1.0).contains(&px) && (0.0..=1.0).contains(&py)
}

/// `C_Map.GetAreaInfo(areaID)`: the area's localized name, nil for a non-number, an id below 1
/// or an area with no name.
fn area_info(lua: &Lua, area: Value) -> mlua::Result<Option<String>> {
    let id = int_arg(lua, &area).filter(|id| *id > 0);
    Ok(id.and_then(|id| names(lua).area(id as u32).map(str::to_owned)))
}

/// `C_Map.GetAreas()`: every named area's name, keyed by area id.
fn areas(lua: &Lua, (): ()) -> mlua::Result<Table> {
    let names = names(lua);
    let out = lua.create_table()?;
    for (&id, name) in names.areas.iter().filter(|(&id, _)| id > 0) {
        out.raw_set(id, name.as_str())?;
    }
    Ok(out)
}

/// `C_Map.GetMapAreaIDs()`: each zone row's area id keyed by its art folder name; continent rows
/// and unnamed rows are left out, and a later row of a name wins.
fn map_area_ids(lua: &Lua, (): ()) -> mlua::Result<Table> {
    let catalog = catalog(lua);
    let out = lua.create_table()?;
    for row in catalog.rows.values() {
        if row.area != 0 && !row.name.is_empty() {
            out.set(row.name.as_str(), row.area)?;
        }
    }
    Ok(out)
}

/// `PushTriggerInfo`: one trigger's info table, with the zone it lies in and its 0..100 position
/// there when a zone rect holds it.
fn trigger_info(lua: &Lua, catalog: &Catalog, id: u32) -> mlua::Result<Option<Table>> {
    let Some(t) = catalog.triggers.get(&id) else {
        return Ok(None);
    };
    let table = lua.create_table()?;
    table.set("id", id)?;
    table.set("mapID", t.map)?;
    let [x, y, z] = t.position;
    for (key, value) in [("x", x), ("y", y), ("z", z), ("radius", t.radius)] {
        table.set(key, f64::from(value))?;
    }
    table.set("isBox", t.size.iter().any(|s| *s != 0.0))?;
    for (key, value) in [
        ("boxLength", t.size[0]),
        ("boxWidth", t.size[1]),
        ("boxHeight", t.size[2]),
        ("boxYaw", t.yaw),
    ] {
        table.set(key, f64::from(value))?;
    }
    if let Some((area, map_x, map_y)) = catalog.zone_percent(i64::from(t.map), x, y) {
        table.set("areaID", area)?;
        table.set("mapX", map_x)?;
        table.set("mapY", map_y)?;
    }
    Ok(Some(table))
}

/// `C_Map.GetAreaTriggerInfo(triggerID)`: the trigger's info table, nil for no such trigger.
fn area_trigger_info(lua: &Lua, id: Value) -> mlua::Result<Option<Table>> {
    let Some(id) = int_arg(lua, &id).and_then(|id| u32::try_from(id).ok()) else {
        return Ok(None);
    };
    trigger_info(lua, &catalog(lua), id)
}

/// `C_Map.GetAreaTriggers([mapID])`: every trigger's info table in id order, only those on the
/// `Map.dbc` map given a number.
fn area_triggers(lua: &Lua, map: Value) -> mlua::Result<Table> {
    let want = int_arg(lua, &map);
    let catalog = catalog(lua);
    let out = lua.create_table()?;
    let mut n = 0;
    for (&id, t) in &catalog.triggers {
        if want.is_some_and(|map| i64::from(t.map) != map) {
            continue;
        }
        if let Some(info) = trigger_info(lua, &catalog, id)? {
            n += 1;
            out.raw_set(n, info)?;
        }
    }
    Ok(out)
}

/// `ParseSlot`: the 0-based slot of a 1-based decimal suffix no greater than `max`, `None` for an
/// empty one, any other character, or one out of range.
fn parse_slot(digits: &str, max: u32) -> Option<u32> {
    let mut value = 0u32;
    if digits.is_empty() {
        return None;
    }
    for c in digits.bytes() {
        if !c.is_ascii_digit() {
            return None;
        }
        value = value * 10 + u32::from(c - b'0');
        if value > max {
            return None;
        }
    }
    value.checked_sub(1)
}

/// `C_Map.GetBestMapForUnit(unitToken)`: the `AreaTable` zone the unit is in, for the player
/// (`"player"`, or any token naming him) and his group's members, in view or not; nil for anyone
/// else and while the zone is 0. `"partyN"` and `"raidN"` take their slot's member directly, so
/// a suffix that is not a plain slot number (`"party1target"`) names no one.
fn best_map_for_unit(lua: &Lua, token: Value) -> mlua::Result<Option<u32>> {
    let Some(token) = lua.coerce_string(token)? else {
        return Ok(None);
    };
    let token = token.to_str()?.to_owned();
    let query = if token == "player" {
        UnitZoneQuery(None)
    } else {
        let guid = if let Some(rest) = token.strip_prefix("party") {
            parse_slot(rest, 4).and_then(|slot| token_guid(lua, &format!("party{}", slot + 1)))
        } else if let Some(rest) = token.strip_prefix("raid") {
            parse_slot(rest, 40).and_then(|slot| token_guid(lua, &format!("raid{}", slot + 1)))
        } else {
            token_guid(lua, &token)
        };
        let Some(guid) = guid.filter(|g| *g != 0) else {
            return Ok(None);
        };
        if guid == benilla_ui::script::pfui_host::units::own_guid(lua) {
            UnitZoneQuery(None)
        } else {
            UnitZoneQuery(Some(guid))
        }
    };
    // The engine keeps the zone in 16 bits (`SMSG_PARTY_MEMBER_STATS` carries a u16).
    Ok(ask(lua, &query)
        .flatten()
        .map(|zone| u32::from(zone as u16))
        .filter(|zone| *zone != 0))
}

/// `C_Map.GetMapInfo(uiMapID)`.
fn get_map_info(lua: &Lua, id: Value) -> mlua::Result<Option<Table>> {
    let Some(id) = int_arg(lua, &id) else {
        return Ok(None);
    };
    map_info(lua, &catalog(lua), &names(lua), id)
}

/// `C_Map.GetMapChildrenInfo(uiMapID [, mapType, allDescendants])`: the maps below one, one level
/// or all of them, of one `Enum.UIMapType` or any; always a table.
fn map_children_info(lua: &Lua, (id, kind, all): (Value, Value, Value)) -> mlua::Result<Table> {
    let usage = "local info = C_Map.GetMapChildrenInfo(uiMapID [, mapType, allDescendants])";
    let kind =
        benilla_ui::script::pfui_host::client_errors::enum_arg(lua, kind, 2, MAP_TYPE_MAX, usage)?;
    let all = !matches!(all, Value::Nil | Value::Boolean(false));
    let out = lua.create_table()?;
    if let Some(id) = int_arg(lua, &id) {
        append_children(lua, &out, id, kind.map(i64::from), all)?;
    }
    Ok(out)
}

/// `AppendChildren`: the maps one level below `id`, in row order, onto `out`: the world's
/// continents (each open-world map's continent row), or a continent's or an instance map's zones
/// (its map's zone rows); a zone has none. Each child of the asked `kind` goes in, then, with
/// `all`, what is below it, whether or not the child itself was of that kind.
fn append_children(
    lua: &Lua,
    out: &Table,
    id: i64,
    kind: Option<i64>,
    all: bool,
) -> mlua::Result<()> {
    let catalog = catalog(lua);
    let names = names(lua);
    let continents = id == WORLD_UI_MAP_ID;
    let zones_of = (id < 0)
        .then(|| catalog.row_for_ui_map(id))
        .flatten()
        .and_then(|row| Some((row, catalog.row(row)?.map)))
        .filter(|&(row, map)| !catalog.is_stray(row, map))
        .map(|(_, map)| map);
    if !continents && zones_of.is_none() {
        return Ok(());
    }
    for (&row_id, row) in &catalog.rows {
        let child = if continents {
            if row.area != 0
                || catalog.map_type(row.map) != 0
                || catalog.continent_row(row.map) != Some(row_id)
            {
                continue;
            }
            -i64::from(row_id)
        } else {
            if row.area == 0 || Some(row.map) != zones_of {
                continue;
            }
            i64::from(row.area)
        };
        let found = details(&catalog, &names, child);
        if let Some(found) = found.filter(|found| kind.is_none_or(|kind| found.kind == kind)) {
            out.raw_push(details_table(lua, child, found)?)?;
        }
        if all {
            append_children(lua, out, child, kind, all)?;
        }
    }
    Ok(())
}

/// `C_Map.GetMapInfoAtPosition(uiMapID, x, y)`: the zone at a 0..1 point on a map (through the
/// world point under it, [`Catalog::zone_percent`]), nil on none.
fn map_info_at_position(
    lua: &Lua,
    (id, x, y): (Value, Value, Value),
) -> mlua::Result<Option<Table>> {
    let (Some(id), Some(px), Some(py)) =
        (int_arg(lua, &id), number_arg(lua, &x), number_arg(lua, &y))
    else {
        return Ok(None);
    };
    let catalog = catalog(lua);
    let zone = catalog.row_for_ui_map(id).and_then(|row| {
        let (wx, wy) = catalog.world_from_row(row, px, py)?;
        let map = catalog.row(row)?.map;
        catalog.zone_percent(i64::from(map), wx as f32, wy as f32)
    });
    match zone {
        Some((area, _, _)) => map_info(lua, &catalog, &names(lua), i64::from(area)),
        None => Ok(None),
    }
}

/// `C_Map.MapHasArt(uiMapID)`: the map's art folder ships its first background tile.
fn map_has_art(lua: &Lua, id: Value) -> mlua::Result<bool> {
    let catalog = catalog(lua);
    let dir = int_arg(lua, &id).and_then(|id| map_dir(&catalog, id));
    Ok(has_art(&catalog, dir.as_deref()))
}

/// `C_Map.GetMapArtLayers(uiMapID)`: the one fixed layer of a map with art, the 1002x668 canvas
/// in 256-pixel tiles at scale 1; empty with no art.
fn map_art_layers(lua: &Lua, id: Value) -> mlua::Result<Table> {
    let out = lua.create_table()?;
    let catalog = catalog(lua);
    let dir = int_arg(lua, &id).and_then(|id| map_dir(&catalog, id));
    if has_art(&catalog, dir.as_deref()) {
        let layer = lua.create_table()?;
        for (key, value) in [
            ("layerWidth", CANVAS[0]),
            ("layerHeight", CANVAS[1]),
            ("tileWidth", TILE_SIZE),
            ("tileHeight", TILE_SIZE),
            ("minScale", 1.0),
            ("maxScale", 1.0),
            ("additionalZoomSteps", 0.0),
        ] {
            layer.set(key, value)?;
        }
        out.raw_set(1, layer)?;
    }
    Ok(out)
}

/// `C_Map.GetMapArtLayerTextures(uiMapID, layerIndex)`: layer 1's background tiles that ship,
/// as texture paths, left to right then top to bottom; empty for another layer or no art.
fn map_art_layer_textures(lua: &Lua, (id, layer): (Value, Value)) -> mlua::Result<Table> {
    let out = lua.create_table()?;
    let (Some(id), Some(layer)) = (int_arg(lua, &id), int_arg(lua, &layer)) else {
        return Ok(out);
    };
    let catalog = catalog(lua);
    let (Some(dir), Some(files)) = (
        (layer == 1).then(|| map_dir(&catalog, id)).flatten(),
        catalog.files.as_ref(),
    ) else {
        return Ok(out);
    };
    if dir.is_empty() {
        return Ok(out);
    }
    let mut n = 0;
    for tile in 1..=DETAIL_TILES {
        let path = tile_path(&dir, tile);
        if files.exists(&format!("{path}.blp")) {
            n += 1;
            out.raw_set(n, path)?;
        }
    }
    Ok(out)
}

/// `C_Map.GetPlayerMapPosition(uiMapID, unitToken[, buf])`: a unit in view's 0..1 position on a
/// map, nil off it. Given a table as `buf` (a ClassicAPI extension), the position goes into its
/// `x` and `y` and it is returned instead of a new vector.
fn player_map_position(lua: &Lua, (id, token, buf): (Value, Value, Value)) -> mlua::Result<Value> {
    let id = int_arg(lua, &id);
    let token = lua.coerce_string(token)?;
    let (Some(id), Some(token)) = (id, token) else {
        return Ok(Value::Nil);
    };
    let position = token_guid(lua, &token.to_str()?)
        .and_then(|guid| ask(lua, &UnitMapPositionQuery(guid)).flatten());
    let catalog = catalog(lua);
    let at = catalog
        .row_for_ui_map(id)
        .zip(position)
        .and_then(|(row, ([x, y, _], map))| {
            // Deviation: the DLL projects the unit's position into the row's rect whatever map the
            // unit is on, so a unit on another continent or in an instance can read a position on a
            // zone whose rect happens to hold its coordinates; this reads nil unless the unit is on
            // the row's map (CLASSICAPI-FINDINGS.md 18).
            (catalog.row(row)?.map == map)
                .then(|| catalog.percent_in_row(row, x, y))
                .flatten()
        });
    let Some((px, py)) = at.filter(|&(px, py)| on_map(px, py)) else {
        return Ok(Value::Nil);
    };
    drop(catalog);
    if let Value::Table(buf) = buf {
        buf.set("x", px)?;
        buf.set("y", py)?;
        return Ok(Value::Table(buf));
    }
    Ok(Value::Table(vector(lua, px, py)?))
}

/// `C_Map.GetWorldPosFromMapPos(uiMapID, mapPosition)`: the `Map.dbc` map and the world position
/// (x north, y west) of a 0..1 point on a map; nil for a map with no world rect.
fn world_pos_from_map_pos(lua: &Lua, (id, pos): (Value, Value)) -> mlua::Result<MultiValue> {
    let id = int_arg(lua, &id).filter(|_| matches!(pos, Value::Table(_)));
    let pos = read_vector(lua, &pos)?;
    let catalog = catalog(lua);
    let found = id.zip(pos).and_then(|(id, (mx, my))| {
        let row = catalog.row_for_ui_map(id)?;
        Some((catalog.row(row)?.map, catalog.world_from_row(row, mx, my)?))
    });
    drop(catalog);
    let Some((map, (wx, wy))) = found else {
        return Ok(MultiValue::from_vec(vec![Value::Nil]));
    };
    Ok(MultiValue::from_vec(vec![
        Value::Integer(i64::from(map)),
        Value::Table(vector(lua, wx, wy)?),
    ]))
}

/// `C_Map.GetMapPosFromWorldPos(continentID, worldPosition[, overrideUiMapID])`: the zone a
/// world point on a `Map.dbc` map lies in ([`Catalog::zone_percent`]) and its 0..1 position
/// there, or with an override that map and the point's position on it, nil off it.
fn map_pos_from_world_pos(
    lua: &Lua,
    (continent, pos, over): (Value, Value, Value),
) -> mlua::Result<MultiValue> {
    let continent = int_arg(lua, &continent).filter(|_| matches!(pos, Value::Table(_)));
    let over = int_arg(lua, &over);
    let pos = read_vector(lua, &pos)?;
    let catalog = catalog(lua);
    let found = continent.zip(pos).and_then(|(continent, (wx, wy))| {
        let (wx, wy) = (wx as f32, wy as f32);
        match over {
            Some(over) => {
                let row = catalog.row_for_ui_map(over)?;
                // Deviation: the DLL projects the point into the override's rect whatever map
                // the override is on, so a point given for one continent lands on a zone of
                // another; this reads nil unless the override is on `continentID`
                // (CLASSICAPI-FINDINGS.md 18).
                if i64::from(catalog.row(row)?.map) != continent {
                    return None;
                }
                let (px, py) = catalog
                    .percent_in_row(row, wx, wy)
                    .filter(|&(px, py)| on_map(px, py))?;
                Some((over, px * 100.0, py * 100.0))
            }
            None => catalog
                .zone_percent(continent, wx, wy)
                .map(|(area, x, y)| (i64::from(area), x, y)),
        }
    });
    drop(catalog);
    let Some((id, map_x, map_y)) = found else {
        return Ok(MultiValue::from_vec(vec![Value::Nil]));
    };
    Ok(MultiValue::from_vec(vec![
        Value::Integer(id),
        Value::Table(vector(lua, map_x / 100.0, map_y / 100.0)?),
    ]))
}

/// `C_Map.GetMapRectOnMap(uiMapID, topUiMapID)`: the 0..1 rectangle a map's world rect covers on
/// another, `minX, maxX, minY, maxY`; the map's own continent when the top names no map (or is
/// 0); nothing when either has no rect.
fn map_rect_on_map(lua: &Lua, (id, top): (Value, Value)) -> mlua::Result<MultiValue> {
    let id = int_arg(lua, &id).unwrap_or(0);
    let top = int_arg(lua, &top).unwrap_or(0);
    let catalog = catalog(lua);
    let rect = catalog.row_for_ui_map(id).and_then(|row| {
        let row = catalog.row(row)?;
        let top_row = (top != 0)
            .then(|| catalog.row_for_ui_map(top))
            .flatten()
            .or_else(|| catalog.continent_row(row.map))?;
        // Deviation: the DLL projects the map's rect onto the top map whatever map each is on,
        // so a city on one continent gets a rect on a zone of the other (pfQuest's visited-city
        // test asks every capital against the shown map); this answers nothing unless both are
        // on the same `Map.dbc` map (CLASSICAPI-FINDINGS.md 18).
        if catalog.row(top_row)?.map != row.map {
            return None;
        }
        let r = row.rect;
        let a = catalog.percent_in_row(top_row, r.top as f32, r.left as f32)?;
        let b = catalog.percent_in_row(top_row, r.bottom as f32, r.right as f32)?;
        Some([a.0.min(b.0), a.0.max(b.0), a.1.min(b.1), a.1.max(b.1)])
    });
    Ok(rect.map_or_else(MultiValue::new, |rect| {
        MultiValue::from_vec(rect.into_iter().map(Value::Number).collect())
    }))
}

/// `C_Map.GetMapWorldSize([areaID])`: the zone's world rect size in yards, `width` across world
/// Y and `height` along world X; the shown map's with no number; nothing with no row.
fn map_world_size(lua: &Lua, area: Value) -> mlua::Result<MultiValue> {
    let catalog = catalog(lua);
    let row = match number_arg(lua, &area) {
        Some(area) => catalog.row_for_area(area as i64 as u32),
        None => catalog.viewed_row(lua),
    };
    Ok(row
        .and_then(|row| catalog.row(row))
        .map_or_else(MultiValue::new, |row| {
            let r = row.rect;
            MultiValue::from_vec(vec![
                Value::Number(r.left - r.right),
                Value::Number(r.top - r.bottom),
            ])
        }))
}

/// Set the tree and coordinate readers on `C_Map`.
pub(crate) fn install(lua: &Lua, api: &Table) -> mlua::Result<()> {
    api.set("GetAreaInfo", lua.create_function(area_info)?)?;
    api.set("GetAreas", lua.create_function(areas)?)?;
    api.set("GetMapAreaIDs", lua.create_function(map_area_ids)?)?;
    api.set(
        "GetAreaTriggerInfo",
        lua.create_function(area_trigger_info)?,
    )?;
    api.set("GetAreaTriggers", lua.create_function(area_triggers)?)?;
    api.set("GetBestMapForUnit", lua.create_function(best_map_for_unit)?)?;
    api.set("GetMapInfo", lua.create_function(get_map_info)?)?;
    api.set(
        "GetMapChildrenInfo",
        lua.create_function(map_children_info)?,
    )?;
    api.set(
        "GetMapInfoAtPosition",
        lua.create_function(map_info_at_position)?,
    )?;
    api.set(
        "GetFallbackWorldMapID",
        lua.create_function(|_, ()| Ok(WORLD_UI_MAP_ID))?,
    )?;
    api.set("MapHasArt", lua.create_function(map_has_art)?)?;
    api.set("GetMapArtLayers", lua.create_function(map_art_layers)?)?;
    api.set(
        "GetMapArtLayerTextures",
        lua.create_function(map_art_layer_textures)?,
    )?;
    api.set(
        "GetPlayerMapPosition",
        lua.create_function(player_map_position)?,
    )?;
    api.set(
        "GetWorldPosFromMapPos",
        lua.create_function(world_pos_from_map_pos)?,
    )?;
    api.set(
        "GetMapPosFromWorldPos",
        lua.create_function(map_pos_from_world_pos)?,
    )?;
    api.set("GetMapRectOnMap", lua.create_function(map_rect_on_map)?)?;
    api.set("GetMapWorldSize", lua.create_function(map_world_size)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::maps::{Area, Catalog, Files, MapArea, Names, Overlay, Rect, Trigger};
    use benilla_ui::script::live::LiveAsk;
    use benilla_ui::script::pfui_host::maps::{UnitMapPositionQuery, UnitZoneQuery};
    use benilla_ui::script::{CallHost, CallTail, ScriptCall, UiScript, UnitGuids};

    fn rect(left: f64, right: f64, top: f64, bottom: f64) -> Rect {
        Rect {
            left,
            right,
            top,
            bottom,
        }
    }

    /// Kalimdor (row 1) with Durotar (2, its overlay under world (-100, -100)) and the Barrens
    /// (3, whose rect holds that point deeper); a stray zero-rect "World" row (4); the Eastern
    /// Kingdoms (5) with Elwynn (6), whose rect has Durotar's numbers; Warsong Gulch (7).
    fn catalog() -> Catalog {
        let row = |map, area, name: &str, rect| MapArea {
            map,
            area,
            name: name.into(),
            rect,
            overlays: Vec::new(),
        };
        let mut durotar = row(1, 14, "Durotar", rect(0.0, -1000.0, 0.0, -1000.0));
        durotar.overlays.push(Overlay {
            hit: [0, 0, 200, 300],
            ..Default::default()
        });
        let mut catalog = Catalog::default();
        catalog.rows.extend([
            (
                1,
                row(1, 0, "Kalimdor", rect(1000.0, -1000.0, 2000.0, -2000.0)),
            ),
            (2, durotar),
            (3, row(1, 17, "Barrens", rect(500.0, -500.0, 500.0, -500.0))),
            (4, row(0, 0, "World", Rect::default())),
            (
                5,
                row(0, 0, "Azeroth", rect(3000.0, -3000.0, 3000.0, -3000.0)),
            ),
            (6, row(0, 12, "Elwynn", rect(0.0, -1000.0, 0.0, -1000.0))),
            (
                7,
                row(
                    489,
                    3277,
                    "WarsongGulch",
                    rect(100.0, -100.0, 100.0, -100.0),
                ),
            ),
        ]);
        catalog.map_types.extend([(0, 0), (1, 0), (489, 3)]);
        for area in [14, 17, 12, 3277] {
            catalog.areas.insert(area, Area::default());
        }
        let trigger = |map, position, radius, size| Trigger {
            map,
            position,
            radius,
            size,
            yaw: 0.5,
        };
        catalog.triggers.extend([
            (1, trigger(1, [-100.0, -100.0, 5.0], 3.0, [0.0; 3])),
            (2, trigger(489, [0.0, 0.0, 0.0], 0.0, [10.0, 20.0, 5.0])),
            (3, trigger(1, [5000.0, 5000.0, 0.0], 3.0, [0.0; 3])),
        ]);
        catalog.with_files(Files::new(|path| {
            [
                "Interface\\WorldMap\\Durotar\\Durotar1.blp",
                "Interface\\WorldMap\\Durotar\\Durotar3.blp",
            ]
            .contains(&path)
            .then(Vec::new)
        }))
    }

    fn script() -> UiScript {
        let mut script = UiScript::new().unwrap();
        script.keep_calls();
        crate::install(&script).unwrap();
        catalog().install(script.lua()).unwrap();
        let mut names = Names::default();
        names.areas.extend([
            (14, "Durotar".to_owned()),
            (17, "The Barrens".to_owned()),
            (12, "Elwynn Forest".to_owned()),
        ]);
        names.maps.extend([
            (0, "Eastern Kingdoms".to_owned()),
            (1, "Kalimdor".to_owned()),
            (489, "Warsong Gulch".to_owned()),
        ]);
        names.install(script.lua()).unwrap();
        script
            .run("Vector2DMixin = { GetXY = function(self) return self.x, self.y end }")
            .unwrap();
        script
    }

    #[test]
    fn area_names_and_map_folders_read_the_catalog() {
        script()
            .run(
                r#"
            assert(C_Map.GetAreaInfo(14) == "Durotar" and C_Map.GetAreaInfo("17") == "The Barrens")
            assert(C_Map.GetAreaInfo(0) == nil and C_Map.GetAreaInfo(3277) == nil)
            assert(C_Map.GetAreaInfo() == nil and C_Map.GetAreaInfo("x") == nil)
            local areas = C_Map.GetAreas()
            assert(areas[12] == "Elwynn Forest" and areas[3277] == nil)
            local ids = C_Map.GetMapAreaIDs()
            assert(ids.Durotar == 14 and ids.WarsongGulch == 3277 and ids.Kalimdor == nil)
        "#,
            )
            .unwrap();
    }

    #[test]
    fn the_map_tree_has_the_world_its_continents_zones_and_dungeons() {
        script()
            .run(
                r#"
            assert(C_Map.GetFallbackWorldMapID() == 947)
            local world = C_Map.GetMapInfo(947)
            assert(world.name == "World" and world.mapType == 1 and world.parentMapID == 0)
            local zone = C_Map.GetMapInfo(14)
            assert(zone.mapID == 14 and zone.name == "Durotar" and zone.mapType == 3)
            assert(zone.parentMapID == -1 and zone.flags == 0)
            local kalimdor = C_Map.GetMapInfo(-1)
            assert(kalimdor.name == "Kalimdor" and kalimdor.mapType == 2 and kalimdor.parentMapID == 947)
            local wsg = C_Map.GetMapInfo(-7)
            assert(wsg.name == "Warsong Gulch" and wsg.mapType == 4 and wsg.parentMapID == 0)
            -- A stray zero-rect row, and a zone row named negatively, name no map.
            assert(C_Map.GetMapInfo(-4) == nil and C_Map.GetMapInfo(-2) == nil)
            assert(C_Map.GetMapInfo(0) == nil and C_Map.GetMapInfo(999) == nil)
            -- A zone of a map with no continent row has no parent, and no name without one.
            local battle = C_Map.GetMapInfo(3277)
            assert(battle.parentMapID == 0 and battle.name == "")
            local continents = C_Map.GetMapChildrenInfo(947)
            assert(table.getn(continents) == 2 and continents[1].mapID == -1 and continents[2].mapID == -5)
            local zones = C_Map.GetMapChildrenInfo(-1)
            assert(table.getn(zones) == 2 and zones[1].mapID == 14 and zones[2].mapID == 17)
            assert(table.getn(C_Map.GetMapChildrenInfo(-7)) == 1)
            assert(table.getn(C_Map.GetMapChildrenInfo(14)) == 0)
            assert(table.getn(C_Map.GetMapChildrenInfo(-4)) == 0)
            -- Of one type, and every level: a continent's zones come behind it, also when the
            -- continents themselves are not asked for.
            local function ids(...)
              local seen = {}
              for i, map in ipairs(C_Map.GetMapChildrenInfo(unpack(arg))) do seen[i] = map.mapID end
              return table.concat(seen, " ")
            end
            assert(ids(947, Enum.UIMapType.Continent) == "-1 -5" and ids(947, 3) == "")
            assert(ids(947, nil, true) == "-1 14 17 -5 12", ids(947, nil, true))
            assert(ids(947, "3.7", 0) == "14 17 12" and ids(947, Enum.UIMapType.Dungeon, true) == "")
            assert(ids(-1, nil, true) == "14 17" and ids("x", 3, true) == "")
            for _, wrong in ipairs({ 7, -1, "zone", {} }) do
              local ok, err = pcall(C_Map.GetMapChildrenInfo, 947, wrong)
              assert(not ok and err == "bad argument #2 to '?' (Usage: local info = "
                .. "C_Map.GetMapChildrenInfo(uiMapID [, mapType, allDescendants]))", err)
            end
            -- World (-100, -100) on Kalimdor: inside the Barrens' rect deeper, on Durotar's overlay.
            assert(C_Map.GetMapInfoAtPosition(-1, 0.55, 0.525).mapID == 14)
            assert(C_Map.GetMapInfoAtPosition(-1, 0.99, 0.01) == nil)
            assert(C_Map.GetMapInfoAtPosition(947, 0.5, 0.5) == nil)
        "#,
            )
            .unwrap();
    }

    #[test]
    fn map_art_is_the_folder_tiles_that_ship() {
        script()
            .run(
                r#"
            assert(C_Map.MapHasArt(14) == true and C_Map.MapHasArt(17) == false)
            assert(C_Map.MapHasArt(947) == false and C_Map.MapHasArt() == false)
            local tiles = C_Map.GetMapArtLayerTextures(14, 1)
            assert(table.getn(tiles) == 2 and tiles[1] == "Interface\\WorldMap\\Durotar\\Durotar1")
            assert(tiles[2] == "Interface\\WorldMap\\Durotar\\Durotar3")
            assert(table.getn(C_Map.GetMapArtLayerTextures(14, 2)) == 0)
            local layers = C_Map.GetMapArtLayers(14)
            assert(table.getn(layers) == 1 and layers[1].layerWidth == 1002 and layers[1].tileHeight == 256)
            assert(layers[1].maxScale == 1 and layers[1].additionalZoomSteps == 0)
            assert(table.getn(C_Map.GetMapArtLayers(17)) == 0)
        "#,
            )
            .unwrap();
    }

    #[test]
    fn coordinates_cross_between_world_and_map_on_one_map_only() {
        script()
            .run(
                r#"
            local function near(a, b) return math.abs(a - b) < 1e-9 end
            local w, h = C_Map.GetMapWorldSize(14)
            assert(w == 1000 and h == 1000)
            assert(C_Map.GetMapWorldSize() == nil and C_Map.GetMapWorldSize(999) == nil)
            local map, pos = C_Map.GetWorldPosFromMapPos(14, { x = 0.1, y = 0.1 })
            local x, y = pos:GetXY()
            assert(map == 1 and near(x, -100) and near(y, -100))
            assert(C_Map.GetWorldPosFromMapPos(-4, { x = 0, y = 0 }) == nil)
            local id, at = C_Map.GetMapPosFromWorldPos(1, { x = -100, y = -100 })
            assert(id == 14 and near(at.x, 0.1) and near(at.y, 0.1) and at.GetXY)
            id, at = C_Map.GetMapPosFromWorldPos(1, { x = -100, y = -100 }, 17)
            assert(id == 17 and near(at.x, 0.6) and near(at.y, 0.6))
            -- Elwynn's rect has Durotar's numbers, but lies on the other continent.
            assert(C_Map.GetMapPosFromWorldPos(1, { x = -100, y = -100 }, 12) == nil)
            assert(C_Map.GetMapPosFromWorldPos(0, { x = -100, y = -100 }) == 12)
            assert(C_Map.GetMapPosFromWorldPos(1, { x = 9000, y = 9000 }) == nil)
            local minX, maxX, minY, maxY = C_Map.GetMapRectOnMap(14, -1)
            assert(minX == 0.5 and maxX == 1 and minY == 0.5 and maxY == 0.75)
            assert(select(4, C_Map.GetMapRectOnMap(14, 0)) == 0.75)
            assert(select(4, C_Map.GetMapRectOnMap(14, 999999)) == 0.75)
            assert(select('#', C_Map.GetMapRectOnMap(12, 14)) == 0)
            assert(select('#', C_Map.GetMapRectOnMap(999, -1)) == 0)
            Vector2DMixin = nil
            local ok, message = pcall(C_Map.GetWorldPosFromMapPos, 14, { x = 0, y = 0 })
            assert(not ok and message == "unable to find mixin or metatable (Vector2DMixin)", message)
        "#,
            )
            .unwrap();
    }

    #[test]
    fn area_triggers_carry_their_shape_and_zone() {
        script()
            .run(
                r#"
            local one = C_Map.GetAreaTriggerInfo(1)
            assert(one.id == 1 and one.mapID == 1 and one.x == -100 and one.z == 5 and one.radius == 3)
            assert(one.isBox == false and one.boxYaw == 0.5 and one.areaID == 14)
            assert(math.abs(one.mapX - 10) < 1e-9 and math.abs(one.mapY - 10) < 1e-9)
            local two = C_Map.GetAreaTriggerInfo("2")
            assert(two.isBox == true and two.boxWidth == 20 and two.areaID == 3277)
            assert(C_Map.GetAreaTriggerInfo(3).areaID == nil and C_Map.GetAreaTriggerInfo(4) == nil)
            assert(C_Map.GetAreaTriggerInfo(-1) == nil and C_Map.GetAreaTriggerInfo() == nil)
            assert(table.getn(C_Map.GetAreaTriggers()) == 3)
            local kalimdor = C_Map.GetAreaTriggers(1)
            assert(table.getn(kalimdor) == 2 and kalimdor[2].id == 3)
            assert(table.getn(C_Map.GetAreaTriggers(5)) == 0)
        "#,
            )
            .unwrap();
    }

    #[test]
    fn a_units_zone_and_map_position_read_the_host_at_the_call() {
        struct World;
        impl CallHost for World {
            fn apply(&mut self, _: &mut UiScript, _: ScriptCall) -> Option<CallTail> {
                None
            }
            fn read_live(&mut self, ask: &mut LiveAsk<'_>) -> bool {
                ask.answer(|q: &UnitZoneQuery| {
                    Some(match q.0 {
                        None => Some(14),
                        Some(5) => Some(17),
                        Some(6) => Some(0),
                        Some(_) => None,
                    })
                }) || ask.answer(|q: &UnitMapPositionQuery| {
                    Some((q.0 == 3).then_some(([-100.0, -100.0, 0.0], 1)))
                })
            }
        }
        let mut script = script();
        script.set_unit_guids(&UnitGuids {
            player: 3,
            target: 3,
            party: [5, 6, 0, 0],
            held: std::collections::HashMap::from([(3, 0), (5, 0), (6, 0)]),
            ..Default::default()
        });
        script
            .run("assert(C_Map.GetBestMapForUnit('player') == nil, 'no host')")
            .unwrap();
        script.hosted(&mut World, |s| {
            s.run(
                r#"
            assert(C_Map.GetBestMapForUnit("player") == 14 and C_Map.GetBestMapForUnit("target") == 14)
            assert(C_Map.GetBestMapForUnit("party1") == 17 and C_Map.GetBestMapForUnit("party01") == 17)
            -- A zone of 0, a slot past the party, a suffix that is no slot: nil.
            assert(C_Map.GetBestMapForUnit("party2") == nil and C_Map.GetBestMapForUnit("party5") == nil)
            assert(C_Map.GetBestMapForUnit("party1target") == nil)
            assert(C_Map.GetBestMapForUnit("focus") == nil and C_Map.GetBestMapForUnit() == nil)
            local pos = C_Map.GetPlayerMapPosition(14, "player")
            assert(math.abs(pos.x - 0.1) < 1e-9 and math.abs(pos.y - 0.1) < 1e-9 and pos.GetXY)
            assert(math.abs(C_Map.GetPlayerMapPosition(-1, "player").x - 0.55) < 1e-9)
            -- Elwynn's rect holds the coordinates, but the player is on Kalimdor.
            assert(C_Map.GetPlayerMapPosition(12, "player") == nil)
            assert(C_Map.GetPlayerMapPosition(14, "party1") == nil)
            assert(C_Map.GetPlayerMapPosition(14, "garbage") == nil)
            local buf = { x = 0, y = 0, keep = 1 }
            assert(C_Map.GetPlayerMapPosition(17, "player", buf) == buf and buf.keep == 1)
            assert(math.abs(buf.x - 0.6) < 1e-9)
            assert(C_Map.GetPlayerMapPosition(12, "player", buf) == nil and math.abs(buf.x - 0.6) < 1e-9)
        "#,
            )
            .unwrap()
        });
    }
}
