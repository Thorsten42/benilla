//! ClassicAPI's user waypoint on `C_Map`: the one pin the player places on a map, its position
//! re-projected onto another map through world coordinates, and its `worldmap:` hyperlink.
//! `USER_WAYPOINT_UPDATED` fires when it is set, and when a placed pin is cleared. The pin is
//! process state, as the DLL's static is: it lives through a `/reload` and the next character's
//! interface ([`benilla_ui::script::pfui_host::session`]).
//!
//! Follows ClassicAPI's `map/Waypoint.cpp`.

use mlua::{Lua, Table, Value};

use crate::maps::{number_arg, read_vector, vector, Catalog};
use benilla_ui::script::pfui_host::{fire_pfui_event, session};

/// `g_wp`: the pin, `None` when none is placed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct UserWaypoint(Option<Pin>);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pin {
    map: i64,
    x: f64,
    y: f64,
    z: Option<f64>,
}

fn pin(lua: &Lua) -> Option<Pin> {
    session::with(lua, |wp: &mut UserWaypoint| wp.0)
}

fn int_arg(lua: &Lua, value: &Value) -> Option<i64> {
    number_arg(lua, value).map(|n| n as i32 as i64)
}

/// `MapSupportsWaypoint`: the map has a row with a usable rect (the world map has none).
fn supports(lua: &Lua, id: i64) -> bool {
    let catalog = lua.app_data_ref::<Catalog>().expect("map catalog");
    catalog
        .row_for_ui_map(id)
        .and_then(|row| catalog.row(row))
        .is_some_and(|row| row.rect.valid())
}

/// `PushUiMapPoint`: `{ uiMapID, position = vector2, z? }`.
fn ui_map_point(lua: &Lua, p: Pin) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    table.set("uiMapID", p.map)?;
    table.set("position", vector(lua, p.x, p.y)?)?;
    if let Some(z) = p.z {
        table.set("z", z)?;
    }
    Ok(table)
}

/// `ReadUiMapPoint`: a table's numeric `uiMapID`, its `position` vector and an optional `z`.
fn read_ui_map_point(lua: &Lua, value: &Value) -> mlua::Result<Option<Pin>> {
    let Value::Table(t) = value else {
        return Ok(None);
    };
    let Some(map) = int_arg(lua, &t.get::<Value>("uiMapID")?) else {
        return Ok(None);
    };
    let Some((x, y)) = read_vector(lua, &t.get::<Value>("position")?)? else {
        return Ok(None);
    };
    let z = number_arg(lua, &t.get::<Value>("z")?);
    Ok(Some(Pin { map, x, y, z }))
}

/// `strtol` over a decimal field: the number and the rest, `None` with no digits.
fn leading_int(s: &str) -> Option<(i64, &str)> {
    let s = s.trim_start();
    let (sign, digits) = match s.as_bytes().first() {
        Some(b'-') => (-1, &s[1..]),
        Some(b'+') => (1, &s[1..]),
        _ => (1, s),
    };
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    let n = digits[..end].parse::<i64>().ok()?;
    Some((sign * n, &digits[end..]))
}

/// `ParseWorldmapLink`: `worldmap:<uiMapID>:<x>:<y>` anywhere in the text, coordinates scaled by
/// 10000.
fn parse_link(text: &str) -> Option<Pin> {
    let at = text.find("worldmap:")?;
    let (map, rest) = leading_int(&text[at + 9..])?;
    let (xi, rest) = leading_int(rest.strip_prefix(':')?)?;
    let (yi, _) = leading_int(rest.strip_prefix(':')?)?;
    Some(Pin {
        map: map as i32 as i64,
        x: xi as f64 / 10000.0,
        y: yi as f64 / 10000.0,
        z: None,
    })
}

/// `GetUserWaypointPositionForMap`'s projection: the pin's own map as it was placed, another map
/// through the world point, nil off it.
fn position_for_map(lua: &Lua, p: Pin, want: i64) -> Option<(f64, f64)> {
    if want == p.map {
        return Some((p.x, p.y));
    }
    let catalog = lua.app_data_ref::<Catalog>().expect("map catalog");
    let from = catalog.row_for_ui_map(p.map)?;
    let to = catalog.row_for_ui_map(want)?;
    let (wx, wy) = catalog.world_from_row(from, p.x, p.y)?;
    // Deviation: the DLL re-projects through the world point whatever map each row is on, so a
    // pin on one continent can land on a zone of another whose rect holds the same coordinates;
    // this reads nil unless both maps are on the same `Map.dbc` map (CLASSICAPI-FINDINGS.md 18).
    if catalog.row(from)?.map != catalog.row(to)?.map {
        return None;
    }
    catalog
        .percent_in_row(to, wx as f32, wy as f32)
        .filter(|&(px, py)| (0.0..=1.0).contains(&px) && (0.0..=1.0).contains(&py))
}

fn set_waypoint(lua: &Lua, point: Value) -> mlua::Result<bool> {
    let Some(p) = read_ui_map_point(lua, &point)?.filter(|p| supports(lua, p.map)) else {
        return Ok(false);
    };
    session::with(lua, |wp: &mut UserWaypoint| wp.0 = Some(p));
    fire_pfui_event(lua, "USER_WAYPOINT_UPDATED", Vec::new());
    Ok(true)
}

fn clear_waypoint(lua: &Lua, (): ()) -> mlua::Result<()> {
    let had = session::with(lua, |wp: &mut UserWaypoint| wp.0.take().is_some());
    if had {
        fire_pfui_event(lua, "USER_WAYPOINT_UPDATED", Vec::new());
    }
    Ok(())
}

fn hyperlink(p: Pin) -> String {
    // `static_cast<long>(v * 10000.0 + 0.5)`: truncation toward zero.
    let scale = |v: f64| (v * 10000.0 + 0.5) as i64;
    format!(
        "|cffffff00|Hworldmap:{}:{}:{}|h[Map Pin Location]|h|r",
        p.map,
        scale(p.x),
        scale(p.y)
    )
}

/// Set the waypoint functions on `C_Map`.
pub(crate) fn install(lua: &Lua, api: &Table) -> mlua::Result<()> {
    api.set(
        "CanSetUserWaypointOnMap",
        lua.create_function(|lua, id: Value| {
            Ok(int_arg(lua, &id).is_some_and(|id| supports(lua, id)))
        })?,
    )?;
    api.set("SetUserWaypoint", lua.create_function(set_waypoint)?)?;
    api.set(
        "GetUserWaypoint",
        lua.create_function(|lua, ()| pin(lua).map(|p| ui_map_point(lua, p)).transpose())?,
    )?;
    api.set(
        "HasUserWaypoint",
        lua.create_function(|lua, ()| Ok(pin(lua).is_some()))?,
    )?;
    api.set("ClearUserWaypoint", lua.create_function(clear_waypoint)?)?;
    api.set(
        "GetUserWaypointPositionForMap",
        lua.create_function(|lua, id: Value| {
            let at = int_arg(lua, &id)
                .zip(pin(lua))
                .and_then(|(id, p)| position_for_map(lua, p, id));
            at.map(|(x, y)| vector(lua, x, y)).transpose()
        })?,
    )?;
    api.set(
        "GetUserWaypointHyperlink",
        lua.create_function(|lua, ()| Ok(pin(lua).map(hyperlink)))?,
    )?;
    api.set(
        "GetUserWaypointFromHyperlink",
        lua.create_function(|lua, text: Value| {
            let parsed = match text {
                Value::String(s) => parse_link(&s.to_string_lossy()),
                _ => None,
            };
            parsed.map(|p| ui_map_point(lua, p)).transpose()
        })?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{hyperlink, parse_link, Pin};

    #[test]
    fn the_hyperlink_scales_by_ten_thousand_and_parses_back() {
        let p = Pin {
            map: 1411,
            x: 0.5234,
            y: 0.25,
            z: None,
        };
        let link = hyperlink(p);
        assert_eq!(
            link,
            "|cffffff00|Hworldmap:1411:5234:2500|h[Map Pin Location]|h|r"
        );
        assert_eq!(parse_link(&link), Some(p));
        assert_eq!(
            parse_link("worldmap:-3:10000:0"),
            Some(Pin {
                map: -3,
                x: 1.0,
                y: 0.0,
                z: None
            })
        );
        assert_eq!(parse_link("worldmap:12:34"), None);
        assert_eq!(parse_link("item:12:34:56"), None);
    }
}
