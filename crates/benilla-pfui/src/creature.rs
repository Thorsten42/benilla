//! `C_CreatureInfo`'s race, faction, class, family and type lookups, read from the owner's DBCs in
//! the client's locale slot, as the client's own string lookup reads them (an empty string is
//! none). A row is found by its ID; the ID lists walk 1 up to the table's last ID and keep the IDs
//! whose localized name is not empty. The creature cache's calls are the host's
//! ([`benilla_ui::script::pfui_host::data_loads::install_creatures`]).
//!
//! `UnitClassBase` names a unit's class by the same class rows.
//!
//! Follows ClassicAPI's `creature/Info.cpp`, `guid/CreatureInfo.cpp`, `unit/ClassBase.cpp`.

use std::collections::BTreeMap;
use std::io::Cursor;

use benilla_dbc::{DbcParser, FieldType, Record, RecordSet, Schema, SchemaField, StringRef, Value};
use mlua::{Lua, MultiValue};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Race {
    pub id: u32,
    pub name: String,
    pub file: String,
    pub faction: Option<(String, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub classes: BTreeMap<String, String>,
    /// Class tokens in ChrClasses.dbc ID order.
    pub class_order: Vec<String>,
    pub races: BTreeMap<u32, Race>,
    /// `ChrClasses.dbc` by ID, rows with a file string only: the localized name (empty for none)
    /// and the file string (`DBC::ClassName`, `DBC::ClassToken`).
    pub class_ids: BTreeMap<u32, (String, String)>,
    /// `CreatureFamily.dbc` by ID, rows with a localized name only: the name and the icon path
    /// (empty for none).
    pub families: BTreeMap<u32, (String, String)>,
    /// `CreatureType.dbc` by ID, rows with a localized name only.
    pub types: BTreeMap<u32, String>,
    /// `CreatureDisplayInfo.dbc` ID to the race of its dressed extra record
    /// (`CreatureDisplayInfoExtra.dbc` with a bake name), for the displays that have one
    /// (`Model::DisplayInfo::DressRecord`).
    pub display_races: BTreeMap<u32, u32>,
}

impl Catalog {
    /// `read` is the host's read-only MPQ provider. Locale slots match the 1.12 DBC convention;
    /// an empty translation falls back to the first populated name.
    pub fn read(
        read: &dyn Fn(&str) -> Option<Vec<u8>>,
        locale: &str,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let slot = locale_slot(locale);
        let classes = rows(read, "ChrClasses", 17)?;
        let races = rows(read, "ChrRaces", 29)?;
        let factions = rows(read, "FactionTemplate", 14)?;
        let groups = rows(read, "FactionGroup", 12)?;
        let mut names = BTreeMap::new();
        let mut ordered = Vec::new();
        for row in classes.records() {
            let token = string(&classes, row, 14)?;
            let name = localized(&classes, row, 5, slot)?;
            if !token.is_empty() && !name.is_empty() {
                ordered.push((number(row, 0)?, token.clone()));
                names.insert(token, name);
            }
        }
        ordered.sort();
        let mut class_ids = BTreeMap::new();
        for row in classes.records() {
            let file = string(&classes, row, 14)?;
            if !file.is_empty() {
                class_ids.insert(number(row, 0)?, (localized(&classes, row, 5, slot)?, file));
            }
        }
        let mut families = BTreeMap::new();
        let family_rows = rows_as_stored(read, "CreatureFamily")?;
        for row in family_rows.records() {
            let name = localized(&family_rows, row, 8, slot)?;
            if !name.is_empty() {
                families.insert(number(row, 0)?, (name, string(&family_rows, row, 17)?));
            }
        }
        let mut types = BTreeMap::new();
        let type_rows = rows_as_stored(read, "CreatureType")?;
        for row in type_rows.records() {
            let name = localized(&type_rows, row, 1, slot)?;
            if !name.is_empty() {
                types.insert(number(row, 0)?, name);
            }
        }
        let extras = rows_as_stored(read, "CreatureDisplayInfoExtra")?;
        let mut dressed = BTreeMap::new();
        for row in extras.records() {
            if !string(&extras, row, 18)?.is_empty() {
                dressed.insert(number(row, 0)?, number(row, 1)?);
            }
        }
        let displays = rows_as_stored(read, "CreatureDisplayInfo")?;
        let mut display_races = BTreeMap::new();
        for row in displays.records() {
            if let Some(race) = dressed.get(&number(row, 3)?) {
                display_races.insert(number(row, 0)?, *race);
            }
        }
        let mut result = BTreeMap::new();
        for row in races.records() {
            let id = number(row, 0)?;
            let template = number(row, 2)?;
            let mask = factions
                .records()
                .iter()
                .find(|r| number(r, 0).ok() == Some(template))
                .map(|r| number(r, 3))
                .transpose()?
                .unwrap_or(0);
            let mut faction = None;
            for group in groups.records() {
                let bit = number(group, 1)?;
                let name = localized(&groups, group, 3, slot)?;
                if mask & (1 << (bit & 0x1f)) != 0 && !name.is_empty() {
                    faction = Some((string(&groups, group, 2)?, name));
                    break;
                }
            }
            result.insert(
                id,
                Race {
                    id,
                    name: localized(&races, row, 17, slot)?,
                    file: string(&races, row, 15)?,
                    faction,
                },
            );
        }
        Ok(Self {
            classes: names,
            class_order: ordered.into_iter().map(|(_, token)| token).collect(),
            races: result,
            class_ids,
            families,
            types,
            display_races,
        })
    }

    pub fn install(&self, lua: &Lua) -> mlua::Result<()> {
        if !lua.globals().get::<mlua::Value>("C_CreatureInfo")?.is_nil() {
            return Err(mlua::Error::runtime("C_CreatureInfo already installed"));
        }
        // The replay's damage meter reads a recorded player's class and faction group by ID.
        lua.set_app_data(self.clone());
        let api = lua.create_table()?;
        let races = self.races.clone();
        api.set(
            "GetRaceInfo",
            lua.create_function(move |lua, id: mlua::Value| {
                let id = numeric_id(lua, id)?;
                // No row, or a row with no file string, answers nothing.
                let Some(race) = id
                    .and_then(|id| races.get(&id))
                    .filter(|r| !r.file.is_empty())
                else {
                    return Ok(MultiValue::new());
                };
                let table = lua.create_table()?;
                table.set("raceName", race.name.as_str())?;
                table.set("clientFileString", race.file.as_str())?;
                table.set("raceID", race.id)?;
                Ok(MultiValue::from_iter([mlua::Value::Table(table)]))
            })?,
        )?;
        let races = self.races.clone();
        api.set(
            "GetFactionInfo",
            lua.create_function(move |lua, id: mlua::Value| {
                let id = numeric_id(lua, id)?;
                let Some((tag, name)) = id
                    .and_then(|id| races.get(&id))
                    .and_then(|r| r.faction.as_ref())
                else {
                    return Ok(MultiValue::new());
                };
                let table = lua.create_table()?;
                table.set("name", name.as_str())?;
                table.set("groupTag", tag.as_str())?;
                Ok(MultiValue::from_iter([mlua::Value::Table(table)]))
            })?,
        )?;
        api.set(
            "GetCreatureID",
            lua.create_function(benilla_ui::script::pfui_host::units::creature_id)?,
        )?;
        let classes = self.class_ids.clone();
        api.set(
            "GetClassInfo",
            lua.create_function(move |lua, id: mlua::Value| {
                let Some((id, (name, file))) =
                    numeric_id(lua, id)?.and_then(|id| classes.get(&id).map(|c| (id, c)))
                else {
                    return Ok(MultiValue::new());
                };
                let table = lua.create_table()?;
                table.set("className", name.as_str())?;
                table.set("classFile", file.as_str())?;
                table.set("classID", id)?;
                Ok(MultiValue::from_iter([mlua::Value::Table(table)]))
            })?,
        )?;
        let families = self.families.clone();
        api.set(
            "GetCreatureFamilyInfo",
            lua.create_function(move |lua, id: mlua::Value| {
                let Some((id, (name, icon))) =
                    numeric_id(lua, id)?.and_then(|id| families.get(&id).map(|f| (id, f)))
                else {
                    return Ok(MultiValue::new());
                };
                let table = lua.create_table()?;
                table.set("id", id)?;
                table.set("name", name.as_str())?;
                table.set("iconFile", icon.as_str())?;
                Ok(MultiValue::from_iter([mlua::Value::Table(table)]))
            })?,
        )?;
        let family_ids: Vec<u32> = self.families.keys().copied().collect();
        api.set(
            "GetCreatureFamilyIDs",
            lua.create_function(move |_, ()| Ok(family_ids.clone()))?,
        )?;
        let types = self.types.clone();
        api.set(
            "GetCreatureTypeInfo",
            lua.create_function(move |lua, id: mlua::Value| {
                let Some((id, name)) =
                    numeric_id(lua, id)?.and_then(|id| types.get(&id).map(|t| (id, t)))
                else {
                    return Ok(MultiValue::new());
                };
                let table = lua.create_table()?;
                table.set("id", id)?;
                table.set("name", name.as_str())?;
                Ok(MultiValue::from_iter([mlua::Value::Table(table)]))
            })?,
        )?;
        let type_ids: Vec<u32> = self.types.keys().copied().collect();
        api.set(
            "GetCreatureTypeIDs",
            lua.create_function(move |_, ()| Ok(type_ids.clone()))?,
        )?;
        benilla_ui::script::pfui_host::data_loads::install_creatures(lua, &api)?;
        benilla_ui::script::pfui_host::player_info::install_display_races(
            lua,
            self.display_races.clone(),
        )?;
        // Deviation: ClassicAPI's addon defines this list (`Util/Constants.lua`, a fixed order) and
        // the DLL does not; the layer sets it in the DBC's class order so pfUI runs in a VM
        // without the addon (the headless audit). The addon's own list replaces it in play.
        lua.globals()
            .set("CLASS_SORT_ORDER", self.class_order.clone())?;
        lua.globals().set("C_CreatureInfo", api)
    }
}

/// The DBCs' localized string slot for `locale`, in the 1.12 order; enUS for an unknown one.
/// `DBC::ClassToken`: class `id`'s file string ("MAGE"), `None` for no such row.
pub(crate) fn class_token(lua: &Lua, id: u32) -> Option<String> {
    let catalog = lua.app_data_ref::<Catalog>()?;
    catalog.class_ids.get(&id).map(|(_, file)| file.clone())
}

/// `UnitClassBase(unit)`: the unit's class as its file string and its ID, the unit and the class
/// found as `UnitClass` finds them; nil for both with none.
pub(crate) fn install_class_base(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    let unit_class: mlua::Function = globals.get("UnitClass")?;
    globals.set(
        "UnitClassBase",
        lua.create_function(move |lua, unit: mlua::Value| {
            if lua.coerce_string(unit.clone())?.is_none() {
                return Err(mlua::Error::runtime("Usage: UnitClassBase(\"unit\")"));
            }
            let (_, token) = unit_class.call::<(mlua::Value, Option<String>)>(unit)?;
            let id = token.as_deref().and_then(|token| class_id(lua, token));
            Ok((token, id))
        })?,
    )
}

/// The ID of the class whose file string is `token`.
fn class_id(lua: &Lua, token: &str) -> Option<u32> {
    let catalog = lua.app_data_ref::<Catalog>()?;
    let row = catalog
        .class_ids
        .iter()
        .find(|(_, (_, file))| file == token);
    row.map(|(id, _)| *id)
}

/// `Creature::Info::FactionGroupForRace`'s English group ("Alliance"), `None` for none.
pub(crate) fn faction_group(lua: &Lua, race: u32) -> Option<String> {
    let catalog = lua.app_data_ref::<Catalog>()?;
    catalog
        .races
        .get(&race)
        .and_then(|r| r.faction.as_ref())
        .map(|(tag, _)| tag.clone())
}

pub(crate) fn locale_slot(locale: &str) -> usize {
    [
        "enUS", "koKR", "frFR", "deDE", "zhCN", "zhTW", "esES", "esMX",
    ]
    .iter()
    .position(|candidate| *candidate == locale)
    .unwrap_or(0)
}

/// A number argument (a numeric string too) truncated to an int, as `(int)lua_tonumber`; none for
/// anything else or an id below 1.
pub(crate) fn numeric_id(lua: &Lua, id: mlua::Value) -> mlua::Result<Option<u32>> {
    Ok(lua
        .coerce_number(id)?
        .filter(|n| n.is_finite() && *n >= 1.0 && *n < 2_147_483_648.0)
        .map(|n| n as u32))
}

pub(crate) fn rows(
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
    name: &str,
    fields: usize,
) -> Result<RecordSet, Box<dyn std::error::Error>> {
    let path = format!("DBFilesClient/{name}.dbc");
    let bytes = read(&path).ok_or_else(|| format!("missing {path}"))?;
    let mut schema = Schema::new(name);
    for i in 0..fields {
        schema.add_field(SchemaField::new(format!("f{i}"), FieldType::UInt32));
    }
    Ok(DbcParser::parse(&mut Cursor::new(bytes.as_slice()))?
        .with_schema(schema)?
        .parse_records()?)
}

/// A table read with as many dword columns as its header says: the layer reads its columns by
/// index and needs no schema of its own.
pub(crate) fn rows_as_stored(
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
    name: &str,
) -> Result<RecordSet, Box<dyn std::error::Error>> {
    let path = format!("DBFilesClient/{name}.dbc");
    let bytes = read(&path).ok_or_else(|| format!("missing {path}"))?;
    let parser = DbcParser::parse(&mut Cursor::new(bytes.as_slice()))?;
    let mut schema = Schema::new(name);
    for i in 0..parser.header().field_count {
        schema.add_field(SchemaField::new(format!("f{i}"), FieldType::UInt32));
    }
    Ok(parser.with_schema(schema)?.parse_records()?)
}

pub(crate) fn number(row: &Record, col: usize) -> Result<u32, Box<dyn std::error::Error>> {
    match row.get_value(col) {
        Some(Value::UInt32(n)) => Ok(*n),
        _ => Err("invalid DBC column".into()),
    }
}

pub(crate) fn string(
    rows: &RecordSet,
    row: &Record,
    col: usize,
) -> Result<String, Box<dyn std::error::Error>> {
    Ok(rows.get_string(StringRef(number(row, col)?))?.to_string())
}

pub(crate) fn localized(
    rows: &RecordSet,
    row: &Record,
    start: usize,
    slot: usize,
) -> Result<String, Box<dyn std::error::Error>> {
    string(rows, row, start + slot)
}
