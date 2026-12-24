//! `C_TaxiMap`: the flight network as `TaxiNodes.dbc`, `TaxiPath.dbc` and `TaxiPathNode.dbc`
//! hold it (every flight master on a continent with its zone, every directed path with its fare,
//! a path's points), and the open flight map's slots, read through the host at the call
//! ([`TaxiSlotQuery`]): each node's id, state and position, and the node chain `TakeTaxiNode`
//! would send for a slot.
//!
//! Follows ClassicAPI's `taxi/Map.cpp`, `taxi/Paths.cpp`.

use std::collections::BTreeMap;

use benilla_ui::script::live::{ask, LiveQuery};
use benilla_ui::script::{TaxiMapQuery, TaxiNodeQuery, TaxiNodeType};
use mlua::{Lua, Table, Value};

use crate::creature::{locale_slot, localized, number, rows_as_stored};
use crate::maps::{number_arg, vector, Catalog as Maps, Names};

/// `Enum.FlightPathFaction`.
const FACTION_NEUTRAL: i64 = 0;
const FACTION_HORDE: i64 = 1;
const FACTION_ALLIANCE: i64 = 2;

/// `Enum.FlightPathState`.
const STATE_CURRENT: i64 = 0;
const STATE_REACHABLE: i64 = 1;
const STATE_UNREACHABLE: i64 = 2;

/// The longest route `GetTaxiRoute` returns (`int ids[64]`).
const MAX_ROUTE: usize = 64;

/// A `TaxiNodes.dbc` row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    pub map: u32,
    pub pos: [f32; 3],
    pub name: String,
    pub mount_horde: u32,
    pub mount_alliance: u32,
}

/// A `TaxiPath.dbc` row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Path {
    pub from: u32,
    pub to: u32,
    pub cost: u32,
}

/// A `TaxiPathNode.dbc` row.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub index: u32,
    pub pos: [f32; 3],
    pub map: u32,
}

/// The three tables by id, in id order as the DLL walks them.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub nodes: BTreeMap<u32, Node>,
    pub paths: BTreeMap<u32, Path>,
    /// Each path's points in file order.
    pub points: BTreeMap<u32, Vec<Point>>,
}

impl Catalog {
    pub fn read(
        read: &dyn Fn(&str) -> Option<Vec<u8>>,
        locale: &str,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let slot = locale_slot(locale);
        let float = |row, col| number(row, col).map(f32::from_bits);
        let mut catalog = Self::default();
        let nodes = rows_as_stored(read, "TaxiNodes")?;
        for row in nodes.records() {
            catalog.nodes.insert(
                number(row, 0)?,
                Node {
                    map: number(row, 1)?,
                    pos: [float(row, 2)?, float(row, 3)?, float(row, 4)?],
                    name: localized(&nodes, row, 5, slot)?,
                    mount_horde: number(row, 14)?,
                    mount_alliance: number(row, 15)?,
                },
            );
        }
        for row in rows_as_stored(read, "TaxiPath")?.records() {
            catalog.paths.insert(
                number(row, 0)?,
                Path {
                    from: number(row, 1)?,
                    to: number(row, 2)?,
                    cost: number(row, 3)?,
                },
            );
        }
        for row in rows_as_stored(read, "TaxiPathNode")?.records() {
            catalog
                .points
                .entry(number(row, 1)?)
                .or_default()
                .push(Point {
                    index: number(row, 2)?,
                    map: number(row, 3)?,
                    pos: [float(row, 4)?, float(row, 5)?, float(row, 6)?],
                });
        }
        Ok(catalog)
    }

    pub fn install(&self, lua: &Lua) -> mlua::Result<()> {
        lua.set_app_data(self.clone());
        Ok(())
    }
}

/// The open map's slot `.0` (0-based) as `TakeTaxiNode` reads it: its node, and the node chain
/// it would send; `None` past the count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaxiSlotQuery(pub usize);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaxiSlot {
    /// The slot's `TaxiNodes` id.
    pub node: u32,
    /// The flight master's node (`[0xbb4a80]`), 0 with none.
    pub current: u32,
    /// Whether a `TaxiPath` row leads straight from the current node to this one.
    pub direct: bool,
    /// The route the search found, both ends included, empty with none.
    pub chain: Vec<u32>,
}

impl LiveQuery for TaxiSlotQuery {
    type Answer = Option<TaxiSlot>;
}

/// `BuildTaxiGraph`: the nodes some path starts or ends at, and those some path ends at.
fn graph(catalog: &Catalog) -> (Vec<u32>, Vec<u32>) {
    let mut endpoint = Vec::new();
    let mut dest = Vec::new();
    for path in catalog.paths.values() {
        endpoint.push(path.from);
        endpoint.push(path.to);
        dest.push(path.to);
    }
    endpoint.sort_unstable();
    dest.sort_unstable();
    (endpoint, dest)
}

/// `IStartsWord`: `name` starts with `prefix`, ASCII case folded, and a space follows.
fn starts_word(name: &str, prefix: &str) -> bool {
    name.len() > prefix.len()
        && name.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
        && name.as_bytes()[prefix.len()] == b' '
}

/// `ZoneSuffix`: the text after the last ", ".
fn zone_suffix(name: &str) -> Option<&str> {
    name.rfind(", ").map(|at| &name[at + 2..])
}

/// `LocationPrefix`: the text before the first ", ".
fn location_prefix(name: &str) -> Option<&str> {
    name.find(", ").map(|at| &name[..at])
}

/// `ResolveZoneByName`: the area whose name is `zone` (ASCII case folded), else the first whose
/// name starts with it as a word; 0 with none.
fn zone_by_name(names: &Names, zone: Option<&str>) -> u32 {
    let Some(zone) = zone.filter(|z| !z.is_empty()) else {
        return 0;
    };
    let mut prefix_hit = 0;
    for (&id, name) in &names.areas {
        if name.eq_ignore_ascii_case(zone) {
            return id;
        }
        if prefix_hit == 0 && starts_word(name, zone) {
            prefix_hit = id;
        }
    }
    prefix_hit
}

/// `PercentInZone`: the 0..100 position of a world point on the area's first usable row, `None`
/// when that row's rect does not hold it.
fn percent_in_zone(maps: &Maps, area: u32, x: f32, y: f32) -> Option<(f64, f64)> {
    let row = maps
        .rows
        .values()
        .find(|row| row.area == area && row.rect.valid())?;
    let (x, y) = (f64::from(x), f64::from(y));
    row.rect
        .contains(x, y)
        .then(|| (row.rect.px(y) * 100.0, row.rect.py(x) * 100.0))
}

/// `C_TaxiMap.GetTaxiNodesForMap([mapID])`: every flight master (a mount for a side and an end of
/// some path; Blizzard's "Generic" marker dropped), on one continent or all of them.
fn nodes_for_map(lua: &Lua, map: Value) -> mlua::Result<Table> {
    let want = number_arg(lua, &map).map(|n| n as i32 as i64);
    let out = lua.create_table()?;
    let catalog = lua.app_data_ref::<Catalog>().expect("taxi catalog");
    let maps = lua.app_data_ref::<Maps>().expect("map catalog");
    let names = lua.app_data_ref::<Names>().expect("map names");
    let (endpoint, dest) = graph(&catalog);
    let mut n = 0;
    for (&id, node) in &catalog.nodes {
        if want.is_some_and(|want| i64::from(node.map) != want) {
            continue;
        }
        if node.mount_horde == 0 && node.mount_alliance == 0 {
            continue;
        }
        if endpoint.binary_search(&id).is_err() || node.name.starts_with("Generic") {
            continue;
        }
        let faction = match (node.mount_horde != 0, node.mount_alliance != 0) {
            (true, true) => FACTION_NEUTRAL,
            (false, true) => FACTION_ALLIANCE,
            _ => FACTION_HORDE,
        };
        let [x, y, z] = node.pos;
        let t = lua.create_table()?;
        t.set("nodeID", id)?;
        t.set("name", node.name.as_str())?;
        t.set("faction", faction)?;
        t.set("reachable", dest.binary_search(&id).is_ok())?;
        t.set("mapID", node.map)?;
        t.set("x", x)?;
        t.set("y", y)?;
        t.set("z", z)?;
        // `ContinentPercent`: (0, 0) when the continent has no usable row.
        let (px, py) = maps
            .continent_row(node.map)
            .and_then(|row| maps.percent_in_row(row, x, y))
            .unwrap_or((0.0, 0.0));
        t.set("position", vector(lua, px, py)?)?;
        let location = zone_by_name(&names, location_prefix(&node.name));
        let zone = zone_by_name(&names, zone_suffix(&node.name));
        let anchor = (location > 0)
            .then(|| percent_in_zone(&maps, location, x, y).map(|at| (location, at)))
            .flatten()
            .or_else(|| {
                (zone > 0)
                    .then(|| percent_in_zone(&maps, zone, x, y).map(|at| (zone, at)))
                    .flatten()
            })
            .or_else(|| {
                maps.zone_percent(i64::from(node.map), x, y)
                    .map(|(area, mx, my)| (area, (mx, my)))
            });
        if let Some((area, (mx, my))) = anchor {
            t.set("areaID", area)?;
            t.set("mapX", mx)?;
            t.set("mapY", my)?;
        }
        n += 1;
        out.raw_set(n, t)?;
    }
    Ok(out)
}

/// `StateFromType`.
fn state(node_type: TaxiNodeType) -> i64 {
    match node_type {
        TaxiNodeType::Current => STATE_CURRENT,
        TaxiNodeType::Reachable => STATE_REACHABLE,
        TaxiNodeType::Distant | TaxiNodeType::Unrouted => STATE_UNREACHABLE,
    }
}

/// `C_TaxiMap.GetAllTaxiNodes([uiMapID])`: the open map's slots; empty with none open. The map
/// argument is ignored, as 1.12 has one taxi map.
fn all_nodes(lua: &Lua, _map: Value) -> mlua::Result<Table> {
    let out = lua.create_table()?;
    let count = ask(lua, &TaxiMapQuery).map_or(0, |head| head.nodes);
    for slot in 0..count {
        let Some(view) = ask(lua, &TaxiNodeQuery(slot)).flatten() else {
            continue;
        };
        let node = ask(lua, &TaxiSlotQuery(slot))
            .flatten()
            .map_or(0, |s| s.node);
        let name = lua
            .app_data_ref::<Catalog>()
            .and_then(|c| c.nodes.get(&node).map(|n| n.name.clone()))
            .unwrap_or(view.name);
        let t = lua.create_table()?;
        t.set("slotIndex", slot + 1)?;
        t.set("name", name)?;
        t.set("nodeID", node)?;
        t.set("state", state(view.node_type))?;
        t.set(
            "position",
            vector(lua, f64::from(view.pos.0), f64::from(view.pos.1))?,
        )?;
        out.raw_set(slot + 1, t)?;
    }
    Ok(out)
}

/// `C_TaxiMap.GetTaxiRoute(slotIndex)`: the node chain `TakeTaxiNode` would send for the slot,
/// the direct hop when a path leads there, else the search's route; nothing for no map, a slot
/// out of range, the current node, or no route.
fn route(lua: &Lua, slot: Value) -> mlua::Result<Option<Table>> {
    let Some(slot) = number_arg(lua, &slot).map(|n| n as i32 as i64) else {
        return Ok(None);
    };
    let count = ask(lua, &TaxiMapQuery).map_or(0, |head| head.nodes);
    if count == 0 || slot < 1 || slot as usize > count {
        return Ok(None);
    }
    let Some(found) = ask(lua, &TaxiSlotQuery(slot as usize - 1)).flatten() else {
        return Ok(None);
    };
    if found.current == 0 || found.node == 0 || found.current == found.node {
        return Ok(None);
    }
    let ids = if found.direct {
        vec![found.current, found.node]
    } else if found.chain.len() >= 2 {
        found.chain.into_iter().take(MAX_ROUTE).collect()
    } else {
        return Ok(None);
    };
    Ok(Some(lua.create_sequence_from(ids)?))
}

/// `C_TaxiMap.GetTaxiPaths()`: every `TaxiPath` row, `{ pathID, fromNodeID, toNodeID, cost }`.
fn paths(lua: &Lua, (): ()) -> mlua::Result<Table> {
    let out = lua.create_table()?;
    let catalog = lua.app_data_ref::<Catalog>().expect("taxi catalog");
    for (i, (&id, path)) in catalog.paths.iter().enumerate() {
        let t = lua.create_table()?;
        t.set("pathID", id)?;
        t.set("fromNodeID", path.from)?;
        t.set("toNodeID", path.to)?;
        t.set("cost", path.cost)?;
        out.raw_set(i + 1, t)?;
    }
    Ok(out)
}

/// `C_TaxiMap.GetTaxiPathWaypoints(pathID)`: the path's points sorted by their index, nothing
/// for an id below 1 or a path with none.
fn path_points(lua: &Lua, path: Value) -> mlua::Result<Option<Table>> {
    let Some(path) = number_arg(lua, &path)
        .map(|n| n as i32 as i64)
        .filter(|id| *id > 0)
    else {
        return Ok(None);
    };
    let mut points = lua
        .app_data_ref::<Catalog>()
        .and_then(|c| c.points.get(&(path as u32)).cloned())
        .unwrap_or_default();
    if points.is_empty() {
        return Ok(None);
    }
    points.sort_by_key(|p| p.index);
    let out = lua.create_table()?;
    for (i, p) in points.into_iter().enumerate() {
        let t = lua.create_table()?;
        t.set("x", p.pos[0])?;
        t.set("y", p.pos[1])?;
        t.set("z", p.pos[2])?;
        t.set("mapID", p.map)?;
        out.raw_set(i + 1, t)?;
    }
    Ok(Some(out))
}

/// Install `C_TaxiMap`, with an empty catalog until the host's is installed.
pub fn install(lua: &Lua) -> mlua::Result<()> {
    Catalog::default().install(lua)?;
    let api = crate::maps::namespace(lua, "C_TaxiMap")?;
    api.set("GetTaxiNodesForMap", lua.create_function(nodes_for_map)?)?;
    api.set("GetAllTaxiNodes", lua.create_function(all_nodes)?)?;
    api.set("GetTaxiRoute", lua.create_function(route)?)?;
    api.set("GetTaxiPaths", lua.create_function(paths)?)?;
    api.set("GetTaxiPathWaypoints", lua.create_function(path_points)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{location_prefix, starts_word, zone_by_name, zone_suffix};
    use crate::maps::Names;

    #[test]
    fn a_nodes_zone_comes_from_its_name() {
        assert_eq!(location_prefix("Orgrimmar, Durotar"), Some("Orgrimmar"));
        assert_eq!(
            zone_suffix("Chillwind Camp, Western Plaguelands"),
            Some("Western Plaguelands")
        );
        assert_eq!(zone_suffix("Moonglade"), None);
        assert!(starts_word("Redridge Mountains", "redridge"));
        assert!(!starts_word("Redridge", "Redridge"));
        let mut names = Names::default();
        names.areas.insert(44, "Redridge Mountains".into());
        names.areas.insert(45, "Arathi Highlands".into());
        names.areas.insert(1637, "Orgrimmar".into());
        assert_eq!(zone_by_name(&names, Some("Redridge")), 44);
        assert_eq!(zone_by_name(&names, Some("ORGRIMMAR")), 1637);
        assert_eq!(zone_by_name(&names, Some("Arathi High")), 0);
        assert_eq!(zone_by_name(&names, None), 0);
    }
}
