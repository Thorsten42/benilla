//! The Classic combat log file's lines (`Logs/WoWCombatLog-<MMDDYY_HHMMSS>.txt`, Classic Era's
//! `COMBAT_LOG_VERSION` 9 layout), packed from the events [`super::combat_log::record`] keeps:
//! retail's GUID strings, a player's name with its realm, the flags in hex, and each suffix as Era
//! writes it (the base amount after each amount, overkill -1 for a hit that does not kill,
//! energize amounts with four decimals, the `ST`/`AOE` tag, a death's trailing 0).
//!
//! Follows ClassicAPI's `combatlog/File.cpp` and `combatlog/LogFile.cpp`.

use std::time::SystemTime;

use crate::combat_log::{Event, Unit};
use benilla_ui::script::ScriptValue as V;

/// The log's version and Era's `WOW_PROJECT_CLASSIC`.
pub const LOG_VERSION: u32 = 9;
pub const PROJECT_ID: u32 = 2;

/// What the packer reads from the client, per line.
pub struct Context<'a> {
    /// The map the player is on, which every object in view shares.
    pub map: i64,
    /// The realm, for a player's name.
    pub realm: &'a str,
    /// A creature's, pet's or game object's template id, 0 when unknown.
    pub template: &'a mut dyn FnMut(u64, Kind) -> u32,
    /// Era's `AOE` tag for a spell (a damage effect with a radius aimed at no single unit).
    pub aoe: &'a dyn Fn(u32) -> bool,
    /// The stored maximum of power type `power` (`Enum.PowerType`) on a unit in view, else 0.
    pub max_power: &'a dyn Fn(u64, i64) -> i64,
    /// With advanced logging, the unit facts of the block, `None` for a unit not in view.
    pub advanced: Option<&'a dyn Fn(u64) -> Option<Advanced>>,
}

/// What Era's advanced block says of one unit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Advanced {
    /// The charmer, creator or summoner, 0 for none.
    pub owner: u64,
    pub player: bool,
    pub health: u32,
    pub max_health: u32,
    /// A player's `Enum.PowerType`, current and max in stored units; `None` for any other unit.
    pub power: Option<(i64, i64, i64)>,
    /// World x and y.
    pub x: f32,
    pub y: f32,
    pub ui_map: i64,
    /// Radians.
    pub facing: f32,
    /// A creature's level; for a player, the average item level Era writes there.
    pub level: i64,
}

/// The server's percent for a player outside the group: floor(health * 100 / max), at most 100,
/// at least 1 while alive.
fn health_percent(health: u32, max: u32) -> i64 {
    if health == 0 || max == 0 {
        return 0;
    }
    let pct = (health as f32 * 100.0 / max as f32) as i64;
    pct.clamp(1, 100)
}

/// Era's advanced block for `guid` (`AdvancedBlock`): zeros for a unit the client cannot resolve.
fn advanced_block(line: &mut String, guid: u64, cx: &mut Context) {
    let facts = if guid == 0 {
        None
    } else {
        cx.advanced.and_then(|f| f(guid))
    };
    let Some(a) = facts else {
        line.push_str(
            ",0000000000000000,0000000000000000,0,0,0,0,0,0,0,-1,0,0,0,0.00,0.00,0,0.0000,0",
        );
        return;
    };
    guid_part(line, guid, cx);
    guid_part(line, a.owner, cx);
    if a.player {
        number(line, health_percent(a.health, a.max_health));
        number(line, 100);
    } else {
        number(line, i64::from(a.health));
        number(line, i64::from(a.max_health));
    }
    // Attack power, spell power, armor, absorb and the slot after it, 0 as Era writes them.
    line.push_str(",0,0,0,0,0");
    match a.power {
        Some((kind, current, max)) => line.push_str(&format!(",{kind},{current},{max},0")),
        None => line.push_str(",-1,0,0,0"),
    }
    line.push_str(&format!(
        ",{:.2},{:.2},{},{:.4}",
        a.x, a.y, a.ui_map, a.facing
    ));
    number(line, a.level);
}

/// Which unit a subevent's advanced block describes (`InfoUnit`): the source, the dest, or none.
fn info_unit(subevent: &str) -> Option<bool> {
    match subevent {
        "SPELL_CAST_SUCCESS" | "SWING_DAMAGE" => Some(true),
        "SPELL_DAMAGE"
        | "SPELL_PERIODIC_DAMAGE"
        | "RANGE_DAMAGE"
        | "DAMAGE_SHIELD"
        | "ENVIRONMENTAL_DAMAGE"
        | "SPELL_HEAL"
        | "SPELL_PERIODIC_HEAL"
        | "SPELL_ENERGIZE"
        | "SPELL_PERIODIC_ENERGIZE"
        | "SPELL_DRAIN"
        | "SPELL_PERIODIC_DRAIN"
        | "SPELL_LEECH"
        | "SPELL_PERIODIC_LEECH" => Some(false),
        _ => None,
    }
}

/// A 1.12 GUID's kind, from its high word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Player,
    Creature,
    Pet,
    GameObject,
    Other,
}

pub fn kind(guid: u64) -> Kind {
    match guid >> 48 {
        0 if guid != 0 => Kind::Player,
        0xF130 => Kind::Creature,
        0xF140 => Kind::Pet,
        0xF110 => Kind::GameObject,
        _ => Kind::Other,
    }
}

/// The template id a GUID packs: a creature's or game object's entry. A pet's packs its number.
pub fn packed_template(guid: u64) -> u32 {
    ((guid >> 24) & 0xFF_FFFF) as u32
}

/// The header line: version, advanced logging, the client build, Era's project.
pub fn header(advanced: bool, build: &str) -> String {
    format!(
        "COMBAT_LOG_VERSION,{LOG_VERSION},ADVANCED_LOG_ENABLED,{},BUILD_VERSION,{build},PROJECT_ID,{PROJECT_ID}",
        u8::from(advanced)
    )
}

/// `ZONE_CHANGE,mapID,"zone",difficultyID`.
pub fn zone_change(map: i64, zone: &str, difficulty: i64) -> String {
    let mut line = format!("ZONE_CHANGE,{map}");
    quoted(&mut line, Some(zone));
    line.push_str(&format!(",{difficulty}"));
    line
}

/// `,"text"` with `"` and `\` escaped, or `,nil`.
pub fn quoted(line: &mut String, text: Option<&str>) {
    let Some(text) = text else {
        line.push_str(",nil");
        return;
    };
    line.push_str(",\"");
    for c in text.chars() {
        if c == '"' || c == '\\' {
            line.push('\\');
        }
        line.push(c);
    }
    line.push('"');
}

pub(crate) fn guid_part(line: &mut String, guid: u64, cx: &mut Context) {
    let low = guid as u32;
    let spawn = low & 0xFF_FFFF;
    let map = cx.map;
    let k = kind(guid);
    let text = match k {
        Kind::Player => format!(",Player-0-{low:08X}"),
        Kind::Creature | Kind::Pet | Kind::GameObject => {
            let name = match k {
                Kind::Creature => "Creature",
                Kind::Pet => "Pet",
                _ => "GameObject",
            };
            let template = (cx.template)(guid, k);
            format!(",{name}-0-0-{map}-0-{template}-{spawn:010X}")
        }
        Kind::Other => format!(",{guid:016X}"),
    };
    line.push_str(&text);
}

fn unit_part(line: &mut String, unit: Option<&Unit>, cx: &mut Context) {
    let Some(u) = unit else {
        line.push_str(",0000000000000000,nil,0x80000000,0x0");
        return;
    };
    guid_part(line, u.guid, cx);
    match &u.name {
        None => line.push_str(",nil"),
        Some(name) if kind(u.guid) == Kind::Player && !cx.realm.is_empty() => {
            quoted(line, Some(&format!("{name}-{}", cx.realm)))
        }
        Some(name) => quoted(line, Some(name)),
    }
    line.push_str(&format!(",0x{:x},0x{:x}", u.flags, u.raid_flags));
}

fn int_of(v: Option<&V>) -> i64 {
    match v {
        Some(V::Int(n)) => *n,
        Some(V::Number(n)) => *n as i64,
        Some(V::Bool(true)) => 1,
        _ => 0,
    }
}

fn number(line: &mut String, n: i64) {
    line.push_str(&format!(",{n}"));
}

/// `,1` or `,nil`.
fn flag(line: &mut String, v: Option<&V>) {
    let on = match v {
        Some(V::Bool(b)) => *b,
        Some(V::Nil) | None => false,
        Some(V::Int(n)) => *n != 0,
        Some(V::Number(n)) => *n != 0.0,
        Some(V::Str(_)) => true,
    };
    line.push_str(if on { ",1" } else { ",nil" });
}

/// A value as it stands: a number, a quoted string, `1` or `nil`.
fn plain(line: &mut String, v: &V) {
    match v {
        V::Nil | V::Bool(false) => line.push_str(",nil"),
        V::Bool(true) => line.push_str(",1"),
        V::Int(n) => number(line, *n),
        V::Number(n) if n.fract() == 0.0 => number(line, *n as i64),
        V::Number(n) => line.push_str(&format!(",{n}")),
        V::Str(s) => quoted(line, Some(s)),
    }
}

/// How many prefix values a subevent carries.
fn prefix_len(subevent: &str) -> usize {
    if subevent.starts_with("SWING_") {
        0
    } else if subevent.starts_with("ENVIRONMENTAL_") {
        1
    } else if subevent.starts_with("SPELL_")
        || subevent.starts_with("RANGE_")
        || subevent.starts_with("DAMAGE_SHIELD")
        || subevent.starts_with("DAMAGE_SPLIT")
    {
        3
    } else {
        0
    }
}

/// The subevents Era tags `ST` or `AOE`.
fn tagged(subevent: &str) -> bool {
    matches!(
        subevent,
        "SPELL_DAMAGE"
            | "SPELL_PERIODIC_DAMAGE"
            | "RANGE_DAMAGE"
            | "DAMAGE_SHIELD"
            | "DAMAGE_SPLIT"
            | "SPELL_MISSED"
            | "SPELL_PERIODIC_MISSED"
            | "DAMAGE_SHIELD_MISSED"
    )
}

/// The event's lines, without the stamp: one, and with advanced logging a `SWING_DAMAGE_LANDED`
/// twin after a `SWING_DAMAGE`, whose block describes the dest.
pub fn pack(event: &Event, cx: &mut Context) -> Vec<String> {
    let mut lines = vec![pack_one(event, cx, false)];
    if cx.advanced.is_some() && event.subevent == "SWING_DAMAGE" {
        lines.push(pack_one(event, cx, true));
    }
    lines
}

fn pack_one(event: &Event, cx: &mut Context, landed: bool) -> String {
    let subevent = event.subevent;
    let mut line = if landed {
        "SWING_DAMAGE_LANDED".to_string()
    } else {
        subevent.to_string()
    };
    unit_part(&mut line, event.source.as_ref(), cx);
    unit_part(&mut line, event.dest.as_ref(), cx);
    let values = &event.values;
    let split = prefix_len(subevent).min(values.len());
    let (prefix, suffix) = values.split_at(split);
    let dest = event.dest.as_ref().map_or(0, |d| d.guid);
    let mut spell = None;
    match prefix {
        [id, name, school] => {
            let id = int_of(Some(id));
            spell = u32::try_from(id).ok();
            number(&mut line, id);
            match name {
                V::Str(s) => quoted(&mut line, Some(s)),
                _ => line.push_str(",nil"),
            }
            line.push_str(&format!(",0x{:x}", int_of(Some(school))));
        }
        [kind] => match kind {
            V::Str(s) => line.push_str(&format!(",{s}")),
            other => plain(&mut line, other),
        },
        _ => {}
    }
    let info = if landed {
        Some(false)
    } else {
        info_unit(subevent)
    };
    if let (Some(source), true) = (info, cx.advanced.is_some()) {
        let unit = if source {
            event.source.as_ref()
        } else {
            event.dest.as_ref()
        };
        advanced_block(&mut line, unit.map_or(0, |u| u.guid), cx);
    }
    let s = |i: usize| suffix.get(i);
    if subevent.ends_with("_DAMAGE") || subevent == "DAMAGE_SHIELD" || subevent == "DAMAGE_SPLIT" {
        // amount, baseAmount, overkill, school, resisted, blocked, absorbed, critical, glancing,
        // crushing.
        let amount = int_of(s(0));
        let over = int_of(s(1));
        number(&mut line, amount);
        number(&mut line, amount);
        number(
            &mut line,
            if over > 0 {
                over
            } else if subevent == "ENVIRONMENTAL_DAMAGE" {
                0
            } else {
                -1
            },
        );
        for i in 2..6 {
            number(&mut line, int_of(s(i)));
        }
        for i in 6..9 {
            flag(&mut line, s(i));
        }
    } else if subevent.ends_with("_MISSED") {
        let kind = match s(0) {
            Some(V::Str(k)) => k.clone(),
            _ => String::new(),
        };
        line.push_str(&format!(",{kind}"));
        flag(&mut line, s(1));
        match kind.as_str() {
            "RESIST" | "BLOCK" => number(&mut line, int_of(s(2))),
            "ABSORB" => {
                number(&mut line, int_of(s(2)));
                number(&mut line, int_of(s(2)));
            }
            _ => {}
        }
    } else if subevent.ends_with("_HEAL") {
        // amount, baseAmount, overhealing, absorbed, critical.
        let amount = int_of(s(0));
        number(&mut line, amount);
        number(&mut line, amount);
        number(&mut line, int_of(s(1)));
        number(&mut line, int_of(s(2)));
        flag(&mut line, s(3));
    } else if subevent.ends_with("_ENERGIZE") {
        // amount, overEnergize, powerType, maxPower; the amounts with four decimals.
        let power = int_of(s(1));
        line.push_str(&format!(",{}.0000,0.0000", int_of(s(0))));
        number(&mut line, power);
        number(&mut line, (cx.max_power)(dest, power));
    } else if subevent.ends_with("_DRAIN") || subevent.ends_with("_LEECH") {
        // amount, powerType, extraAmount, maxPower.
        let power = int_of(s(1));
        number(&mut line, int_of(s(0)));
        number(&mut line, power);
        number(&mut line, int_of(s(2)));
        number(&mut line, (cx.max_power)(dest, power));
    } else if matches!(subevent, "UNIT_DIED" | "UNIT_DESTROYED") {
        // Era's unconsciousOnDeath alone; the recap ID is the client's.
    } else if matches!(
        subevent,
        "SPELL_INTERRUPT"
            | "SPELL_DISPEL"
            | "SPELL_DISPEL_FAILED"
            | "SPELL_STOLEN"
            | "SPELL_AURA_BROKEN_SPELL"
    ) {
        // extraSpellId, "extraSpellName", extraSchool as a number, then the aura type.
        number(&mut line, int_of(s(0)));
        match s(1) {
            Some(V::Str(n)) => quoted(&mut line, Some(n)),
            _ => line.push_str(",nil"),
        }
        number(&mut line, int_of(s(2)));
        for v in suffix.iter().skip(3) {
            aura_or_plain(&mut line, v);
        }
    } else {
        for v in suffix {
            aura_or_plain(&mut line, v);
        }
    }
    if tagged(subevent) {
        line.push_str(if spell.is_some_and(|id| (cx.aoe)(id)) {
            ",AOE"
        } else {
            ",ST"
        });
    }
    if matches!(
        subevent,
        "UNIT_DIED" | "UNIT_DESTROYED" | "PARTY_KILL" | "SPELL_INSTAKILL"
    ) {
        number(&mut line, 0);
    }
    line
}

/// `BUFF`/`DEBUFF` and the other bare words stay unquoted, as Era writes them.
fn aura_or_plain(line: &mut String, v: &V) {
    match v {
        V::Str(s) if s == "BUFF" || s == "DEBUFF" => line.push_str(&format!(",{s}")),
        other => plain(line, other),
    }
}

/// Era's stamp: `M/D/YYYY HH:MM:SS.mmm` in local time, the offset from UTC in hours, two spaces.
/// `local` is the local time's fields (year, month, day, hour, minute, second), `millis` the
/// milliseconds, `offset_minutes` the zone's offset.
pub fn stamp(local: [u32; 6], millis: u32, offset_minutes: i32) -> String {
    let [y, mo, d, h, mi, s] = local;
    let offset = if offset_minutes % 60 == 0 {
        format!("{:+}", offset_minutes / 60)
    } else {
        format!("{:+}", f64::from(offset_minutes) / 60.0)
    };
    format!("{mo}/{d}/{y} {h:02}:{mi:02}:{s:02}.{millis:03}{offset}  ")
}

/// One of Era's world maps (`combatlog/MapChange.cpp`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UiMap {
    pub map: u32,
    pub zone: u32,
    pub id: i64,
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
}

/// Era's world maps (`UiMap` and `UiMapAssignment` of 1.15.9): each continent, zone, city and
/// battleground map with its 1.12 map, zone (0 for the continent) and world box.
#[allow(clippy::excessive_precision)] // Era's values as its data holds them
pub const UI_MAPS: [UiMap; 51] = [
    UiMap {
        map: 0,
        zone: 0,
        id: 1415,
        min_x: -16000.0,
        min_y: -19199.900390625,
        max_x: 7466.6000976562,
        max_y: 16000.0,
    }, // Eastern Kingdoms
    UiMap {
        map: 0,
        zone: 1,
        id: 1426,
        min_x: -7160.4165039062,
        min_y: -3122.9165039062,
        max_x: -3877.0832519531,
        max_y: 1802.0832519531,
    }, // Dun Morogh
    UiMap {
        map: 0,
        zone: 3,
        id: 1418,
        min_x: -7547.9165039062,
        min_y: -4566.6665039062,
        max_x: -5889.5830078125,
        max_y: -2079.1665039062,
    }, // Badlands
    UiMap {
        map: 0,
        zone: 4,
        id: 1419,
        min_x: -12800.0,
        min_y: -4591.6665039062,
        max_x: -10566.666015625,
        max_y: -1241.6666259766,
    }, // Blasted Lands
    UiMap {
        map: 0,
        zone: 8,
        id: 1435,
        min_x: -11150.0,
        min_y: -4516.6665039062,
        max_x: -9620.8330078125,
        max_y: -2222.9165039062,
    }, // Swamp of Sorrows
    UiMap {
        map: 0,
        zone: 10,
        id: 1431,
        min_x: -11516.666015625,
        min_y: -1866.6666259766,
        max_x: -9716.666015625,
        max_y: 833.33331298828,
    }, // Duskwood
    UiMap {
        map: 0,
        zone: 11,
        id: 1437,
        min_x: -4904.1665039062,
        min_y: -4525.0,
        max_x: -2147.9165039062,
        max_y: -389.58331298828,
    }, // Wetlands
    UiMap {
        map: 0,
        zone: 12,
        id: 1429,
        min_x: -10254.166015625,
        min_y: -1935.4166259766,
        max_x: -7939.5830078125,
        max_y: 1535.4166259766,
    }, // Elwynn Forest
    UiMap {
        map: 0,
        zone: 28,
        id: 1422,
        min_x: 499.99996948242,
        min_y: -3883.3332519531,
        max_x: 3366.6665039062,
        max_y: 416.66665649414,
    }, // Western Plaguelands
    UiMap {
        map: 0,
        zone: 33,
        id: 1434,
        min_x: -15422.916015625,
        min_y: -4160.4165039062,
        max_x: -11168.75,
        max_y: 2220.8332519531,
    }, // Stranglethorn Vale
    UiMap {
        map: 0,
        zone: 36,
        id: 1416,
        min_x: -366.66665649414,
        min_y: -2016.6666259766,
        max_x: 1500.0,
        max_y: 783.33331298828,
    }, // Alterac Mountains
    UiMap {
        map: 0,
        zone: 38,
        id: 1432,
        min_x: -6327.0830078125,
        min_y: -4752.0830078125,
        max_x: -4487.5,
        max_y: -1993.7498779297,
    }, // Loch Modan
    UiMap {
        map: 0,
        zone: 40,
        id: 1436,
        min_x: -11733.333007812,
        min_y: -483.33331298828,
        max_x: -9400.0,
        max_y: 3016.6665039062,
    }, // Westfall
    UiMap {
        map: 0,
        zone: 41,
        id: 1430,
        min_x: -11533.333007812,
        min_y: -3333.3332519531,
        max_x: -9866.666015625,
        max_y: -833.33331298828,
    }, // Deadwind Pass
    UiMap {
        map: 0,
        zone: 44,
        id: 1433,
        min_x: -10022.916015625,
        min_y: -3741.6665039062,
        max_x: -8575.0,
        max_y: -1570.8332519531,
    }, // Redridge Mountains
    UiMap {
        map: 0,
        zone: 45,
        id: 1417,
        min_x: -2533.3332519531,
        min_y: -4466.6665039062,
        max_x: -133.33332824707,
        max_y: -866.66662597656,
    }, // Arathi Highlands
    UiMap {
        map: 0,
        zone: 46,
        id: 1428,
        min_x: -8983.3330078125,
        min_y: -3195.8332519531,
        max_x: -7031.2495117188,
        max_y: -266.66665649414,
    }, // Burning Steppes
    UiMap {
        map: 0,
        zone: 47,
        id: 1425,
        min_x: -1100.0,
        min_y: -5425.0,
        max_x: 1466.6666259766,
        max_y: -1575.0,
    }, // The Hinterlands
    UiMap {
        map: 0,
        zone: 51,
        id: 1427,
        min_x: -7587.4995117188,
        min_y: -2554.1665039062,
        max_x: -6100.0,
        max_y: -322.91665649414,
    }, // Searing Gorge
    UiMap {
        map: 0,
        zone: 85,
        id: 1420,
        min_x: 824.99993896484,
        min_y: -1485.4166259766,
        max_x: 3837.4997558594,
        max_y: 3033.3332519531,
    }, // Tirisfal Glades
    UiMap {
        map: 0,
        zone: 130,
        id: 1421,
        min_x: -1133.3332519531,
        min_y: -750.0,
        max_x: 1666.6666259766,
        max_y: 3449.9997558594,
    }, // Silverpine Forest
    UiMap {
        map: 0,
        zone: 139,
        id: 1423,
        min_x: 1218.75,
        min_y: -6056.25,
        max_x: 3799.9997558594,
        max_y: -2185.4165039062,
    }, // Eastern Plaguelands
    UiMap {
        map: 0,
        zone: 267,
        id: 1424,
        min_x: -1733.3332519531,
        min_y: -2133.3332519531,
        max_x: 400.0,
        max_y: 1066.6666259766,
    }, // Hillsbrad Foothills
    UiMap {
        map: 0,
        zone: 1497,
        id: 1458,
        min_x: 1237.8411865234,
        min_y: -86.18240356445,
        max_x: 1877.9453125,
        max_y: 873.19262695313,
    }, // Undercity
    UiMap {
        map: 0,
        zone: 1519,
        id: 1453,
        min_x: -9175.205078125,
        min_y: 36.70063018799,
        max_x: -8278.8505859375,
        max_y: 1380.9714355469,
    }, // Stormwind City
    UiMap {
        map: 0,
        zone: 1537,
        id: 1455,
        min_x: -5096.845703125,
        min_y: -1504.2164306641,
        max_x: -4569.2412109375,
        max_y: -713.59136962891,
    }, // Ironforge
    UiMap {
        map: 1,
        zone: 0,
        id: 1414,
        min_x: -11733.299804688,
        min_y: -19733.2109375,
        max_x: 12799.900390625,
        max_y: 17066.599609375,
    }, // Kalimdor
    UiMap {
        map: 1,
        zone: 14,
        id: 1411,
        min_x: -1716.6666259766,
        min_y: -7249.9995117188,
        max_x: 1808.3332519531,
        max_y: -1962.4998779297,
    }, // Durotar
    UiMap {
        map: 1,
        zone: 15,
        id: 1445,
        min_x: -5533.3330078125,
        min_y: -6225.0,
        max_x: -2033.3332519531,
        max_y: -974.99993896484,
    }, // Dustwallow Marsh
    UiMap {
        map: 1,
        zone: 16,
        id: 1447,
        min_x: 1960.4166259766,
        min_y: -8347.916015625,
        max_x: 5341.6665039062,
        max_y: -3277.0832519531,
    }, // Azshara
    UiMap {
        map: 1,
        zone: 17,
        id: 1413,
        min_x: -5143.75,
        min_y: -7510.4165039062,
        max_x: 1612.4998779297,
        max_y: 2622.9165039062,
    }, // The Barrens
    UiMap {
        map: 1,
        zone: 141,
        id: 1438,
        min_x: 8437.5,
        min_y: -1277.0832519531,
        max_x: 11831.25,
        max_y: 3814.5832519531,
    }, // Teldrassil
    UiMap {
        map: 1,
        zone: 148,
        id: 1439,
        min_x: 3966.6665039062,
        min_y: -3608.3332519531,
        max_x: 8333.3330078125,
        max_y: 2941.6665039062,
    }, // Darkshore
    UiMap {
        map: 1,
        zone: 215,
        id: 1412,
        min_x: -3697.9165039062,
        min_y: -3089.5832519531,
        max_x: -272.91665649414,
        max_y: 2047.9166259766,
    }, // Mulgore
    UiMap {
        map: 1,
        zone: 331,
        id: 1440,
        min_x: 829.16662597656,
        min_y: -4066.6665039062,
        max_x: 4672.9165039062,
        max_y: 1699.9998779297,
    }, // Ashenvale
    UiMap {
        map: 1,
        zone: 357,
        id: 1444,
        min_x: -6999.9995117188,
        min_y: -1508.3332519531,
        max_x: -2366.6665039062,
        max_y: 5441.6665039062,
    }, // Feralas
    UiMap {
        map: 1,
        zone: 361,
        id: 1448,
        min_x: 3299.9997558594,
        min_y: -4108.3330078125,
        max_x: 7133.3330078125,
        max_y: 1641.6666259766,
    }, // Felwood
    UiMap {
        map: 1,
        zone: 400,
        id: 1441,
        min_x: -6899.9995117188,
        min_y: -4833.3330078125,
        max_x: -3966.6665039062,
        max_y: -433.33331298828,
    }, // Thousand Needles
    UiMap {
        map: 1,
        zone: 405,
        id: 1443,
        min_x: -2545.8332519531,
        min_y: -262.5,
        max_x: 452.08331298828,
        max_y: 4233.3330078125,
    }, // Desolace
    UiMap {
        map: 1,
        zone: 406,
        id: 1442,
        min_x: -339.58331298828,
        min_y: -1637.4998779297,
        max_x: 2916.6665039062,
        max_y: 3245.8332519531,
    }, // Stonetalon Mountains
    UiMap {
        map: 1,
        zone: 440,
        id: 1446,
        min_x: -10475.0,
        min_y: -7118.7495117188,
        max_x: -5875.0,
        max_y: -218.74998474121,
    }, // Tanaris
    UiMap {
        map: 1,
        zone: 490,
        id: 1449,
        min_x: -8433.3330078125,
        min_y: -3166.6665039062,
        max_x: -5966.6665039062,
        max_y: 533.33331298828,
    }, // Un'Goro Crater
    UiMap {
        map: 1,
        zone: 493,
        id: 1450,
        min_x: 6952.0830078125,
        min_y: -3689.5832519531,
        max_x: 8491.666015625,
        max_y: -1381.25,
    }, // Moonglade
    UiMap {
        map: 1,
        zone: 618,
        id: 1452,
        min_x: 3799.9997558594,
        min_y: -7416.6665039062,
        max_x: 8533.3330078125,
        max_y: -316.66665649414,
    }, // Winterspring
    UiMap {
        map: 1,
        zone: 1377,
        id: 1451,
        min_x: -8281.25,
        min_y: -945.833984375,
        max_x: -5958.333984375,
        max_y: 2537.5,
    }, // Silithus
    UiMap {
        map: 1,
        zone: 1637,
        id: 1454,
        min_x: 1338.4605712891,
        min_y: -5083.2055664062,
        max_x: 2273.8771972656,
        max_y: -3680.6010742188,
    }, // Orgrimmar
    UiMap {
        map: 1,
        zone: 1638,
        id: 1456,
        min_x: -1545.8332519531,
        min_y: -527.08331298828,
        max_x: -849.99993896484,
        max_y: 516.66662597656,
    }, // Thunder Bluff
    UiMap {
        map: 1,
        zone: 1657,
        id: 1457,
        min_x: 9532.5869140625,
        min_y: 1880.0295410156,
        max_x: 10238.31640625,
        max_y: 2938.3627929688,
    }, // Darnassus
    UiMap {
        map: 30,
        zone: 2597,
        id: 1459,
        min_x: -1739.5832519531,
        min_y: -2456.25,
        max_x: 1085.4166259766,
        max_y: 1781.2498779297,
    }, // Alterac Valley
    UiMap {
        map: 489,
        zone: 3277,
        id: 1460,
        min_x: 862.49993896484,
        min_y: 895.83331298828,
        max_x: 1627.0832519531,
        max_y: 2041.6666259766,
    }, // Warsong Gulch
    UiMap {
        map: 529,
        zone: 3358,
        id: 1461,
        min_x: 337.5,
        min_y: 102.08332824707,
        max_x: 1508.3332519531,
        max_y: 1858.3332519531,
    }, // Arathi Basin
];

/// The world map of a zone on `map`: the zone's own, else the continent's, else none.
pub fn ui_map(map: u32, zone: u32) -> Option<&'static UiMap> {
    let find = |zone: u32| UI_MAPS.iter().find(|m| m.map == map && m.zone == zone);
    find(zone).or_else(|| find(0))
}

/// `MAP_CHANGE,uiMapID,"name",maxX,minX,maxY,minY`.
pub fn map_change(m: &UiMap, name: Option<&str>) -> String {
    let mut line = format!("MAP_CHANGE,{}", m.id);
    quoted(&mut line, name);
    for v in [m.max_x, m.min_x, m.max_y, m.min_y] {
        line.push_str(&format!(",{v:.6}"));
    }
    line
}

/// What the global function `name` answers as text, empty for nothing (`GetRealZoneText`,
/// `GetRealmName`).
pub fn global_text(lua: &mlua::Lua, name: &str) -> String {
    lua.globals()
        .get::<mlua::Function>(name)
        .and_then(|f| f.call::<Option<String>>(()))
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// The player's points in each talent tree, `GetTalentTabInfo`'s third return (`TabInfo`'s
/// `pointsSpent`, as `Combatant.cpp` reads its own).
pub fn own_talent_points(lua: &mlua::Lua) -> [u32; 3] {
    let mut out = [0; 3];
    let Ok(f) = lua.globals().get::<mlua::Function>("GetTalentTabInfo") else {
        return out;
    };
    for (i, slot) in out.iter_mut().enumerate() {
        if let Ok((_, _, points)) = f.call::<(mlua::Value, mlua::Value, Option<u32>)>(i as u32 + 1)
        {
            *slot = points.unwrap_or(0);
        }
    }
    out
}

/// An encounter line (`combatlog/Encounter.cpp`), without the two values the writer knows: the
/// difficulty and, for the start, the map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Encounter {
    /// The first boss's creature ID, Era's `encounterID`.
    pub id: u32,
    pub name: Option<String>,
    pub group_size: u32,
    /// The players its `COMBATANT_INFO` lines name, in `Combatant::WriteGroup`'s order.
    pub group: Vec<u64>,
}

/// What the file writer takes: a combat event, or an encounter's start or end.
#[derive(Clone, Debug)]
pub enum Fed {
    Event(Event),
    Start(Encounter),
    /// The encounter its start named, and a kill or a wipe.
    End(Encounter, bool),
}

/// The entries the file writer takes, with when each was recorded. Filled only while the file is
/// open, so a client that does not log keeps nothing.
#[derive(Default)]
pub struct Feed {
    pub open: bool,
    pub events: Vec<(SystemTime, Fed)>,
    /// The encounter whose start this file has: an end goes only into the file with its start.
    pub encounter: Option<Encounter>,
    /// A loading screen ended (`PLAYER_ENTERING_WORLD`) since the writer last looked.
    pub entered: bool,
}

impl Feed {
    /// Close the feed: what it held is dropped, and so is the start an end would need.
    pub fn close(&mut self) {
        self.open = false;
        self.events.clear();
        self.encounter = None;
    }

    /// Queue the encounter tracker's lines. `name` names a boss from the entry that started it;
    /// `before_last` puts an end before the entry just fed (a kill's end precedes the boss's
    /// `UNIT_DIED`, as in Era's log).
    pub fn encounter_lines(
        &mut self,
        lines: Vec<benilla_ui::script::pfui_host::units::encounter::FileLine>,
        name: &dyn Fn(u64) -> Option<String>,
        before_last: bool,
    ) {
        use benilla_ui::script::pfui_host::units::encounter::FileLine;
        for line in lines {
            match line {
                FileLine::Start {
                    boss,
                    creature,
                    group_size,
                    group,
                } => {
                    if !self.open {
                        self.encounter = None;
                        continue;
                    }
                    let e = Encounter {
                        id: creature,
                        name: name(boss),
                        group_size,
                        group,
                    };
                    self.encounter = Some(e.clone());
                    self.events.push((SystemTime::now(), Fed::Start(e)));
                }
                FileLine::End { success } => {
                    let Some(e) = self.encounter.take() else {
                        continue;
                    };
                    if !self.open {
                        continue;
                    }
                    let entry = (SystemTime::now(), Fed::End(e, success));
                    if before_last && !self.events.is_empty() {
                        let at = self.events.len() - 1;
                        self.events.insert(at, entry);
                    } else {
                        self.events.push(entry);
                    }
                }
            }
        }
    }
}

/// One player's `COMBATANT_INFO` (`combatlog/Combatant.cpp`), as a 1.12 client knows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Combatant {
    pub guid: u64,
    /// 0 Horde, 1 Alliance, by the race's side.
    pub faction: u8,
    /// Strength, agility, stamina, intellect and spirit, and the armor: the player's own only,
    /// as the server sends them to the unit itself; another player's read 0.
    pub stats: [i64; 5],
    pub armor: i64,
    /// The points in each talent tree.
    pub talents: [u32; 3],
    /// The 19 equipment slots in order, shirt and tabard included: `None` for an empty slot.
    pub gear: Vec<Option<Gear>>,
    /// The helpful auras, each with its caster (0 for none) and spell.
    pub auras: Vec<(u64, u32)>,
}

/// One worn item: its ID, the item record's level (0 while the record is not cached), and its
/// permanent and temporary enchants.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gear {
    pub item: u32,
    pub level: u32,
    pub permanent: u32,
    pub temporary: u32,
}

/// `COMBATANT_INFO,guid,faction,<5 stats>,<15 zeros>,armor,0,(talents),(),[gear],[auras],0,0,()`,
/// Era's 32 fields. Field 24 is not known and is written 0, as the DLL writes it.
pub fn combatant_info(c: &Combatant, cx: &mut Context) -> String {
    let mut line = String::from("COMBATANT_INFO");
    guid_part(&mut line, c.guid, cx);
    line.push_str(&format!(",{}", c.faction));
    for stat in c.stats {
        line.push_str(&format!(",{stat}"));
    }
    line.push_str(&",0".repeat(15));
    line.push_str(&format!(
        ",{},0,({},{},{}),()",
        c.armor, c.talents[0], c.talents[1], c.talents[2]
    ));
    line.push_str(",[");
    for slot in 0..19 {
        if slot != 0 {
            line.push(',');
        }
        match c.gear.get(slot).copied().flatten() {
            None => line.push_str("(0,0,(),(),())"),
            Some(g) if g.permanent == 0 && g.temporary == 0 => {
                line.push_str(&format!("({},{},(),(),())", g.item, g.level))
            }
            Some(g) => line.push_str(&format!(
                "({},{},({},{},0),(),())",
                g.item, g.level, g.permanent, g.temporary
            )),
        }
    }
    line.push_str("],[");
    for (i, (caster, spell)) in c.auras.iter().enumerate() {
        let mut triple = String::new();
        guid_part(&mut triple, *caster, cx);
        triple.push_str(&format!(",{spell},1"));
        line.push_str(if i == 0 { &triple[1..] } else { &triple });
    }
    line.push_str("],0,0,()");
    line
}

/// `ENCOUNTER_START,encounterID,"name",difficultyID,groupSize,instanceID,2`.
pub fn encounter_start(e: &Encounter, difficulty: u32, map: i64) -> String {
    let mut line = format!("ENCOUNTER_START,{}", e.id);
    quoted(&mut line, e.name.as_deref());
    line.push_str(&format!(",{difficulty},{},{map},2", e.group_size));
    line
}

/// `ENCOUNTER_END,encounterID,"name",difficultyID,groupSize,success`.
pub fn encounter_end(e: &Encounter, difficulty: u32, success: bool) -> String {
    let mut line = format!("ENCOUNTER_END,{}", e.id);
    quoted(&mut line, e.name.as_deref());
    line.push_str(&format!(
        ",{difficulty},{},{}",
        e.group_size,
        u8::from(success)
    ));
    line
}

/// `EMOTE,sourceGUID,"sourceName",targetGUID,"targetName",text` for a raid boss emote
/// (`CHAT_MSG_RAID_BOSS_EMOTE`), as ClassicAPI's `combatlog/Emote.cpp` writes it: the speaker is the
/// one creature in view with the message's name (0 for none or several), the target's name `nil`
/// when unknown, and the text last and unquoted, its first `%s` the speaker's name, as the chat frame
/// shows it, with line breaks as spaces.
pub fn emote(
    speaker: u64,
    name: &str,
    target: u64,
    target_name: Option<&str>,
    text: &str,
    cx: &mut Context,
) -> String {
    let mut line = String::from("EMOTE");
    guid_part(&mut line, speaker, cx);
    quoted(&mut line, Some(name));
    guid_part(&mut line, target, cx);
    quoted(&mut line, target_name.filter(|n| !n.is_empty()));
    line.push(',');
    let text = text.replacen("%s", name, 1);
    line.extend(
        text.chars()
            .map(|c| if c == '\r' || c == '\n' { ' ' } else { c }),
    );
    line
}

/// Era's difficulty (`Difficulty`): a dungeon 1, a raid of more than 20 players 9, a smaller one
/// 148, anywhere else 0. `instance_type` is `Map.dbc`'s (1 party, 2 raid).
pub fn difficulty(instance_type: u32, group_size: u32) -> u32 {
    match instance_type {
        1 => 1,
        2 if group_size > 20 => 9,
        2 => 148,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(guid: u64, name: &str, flags: u32) -> Option<Unit> {
        Some(Unit {
            guid,
            name: Some(name.into()),
            flags,
            raid_flags: 0,
        })
    }

    fn line(event: &Event) -> String {
        let mut template = |guid: u64, _: Kind| packed_template(guid);
        let aoe = |id: u32| id == 10;
        let max_power = |_: u64, power: i64| if power == 0 { 1500 } else { 0 };
        let mut cx = Context {
            map: 1,
            realm: "Tortoise",
            template: &mut template,
            aoe: &aoe,
            max_power: &max_power,
            advanced: None,
        };
        pack(event, &mut cx).join("\n")
    }

    const ME: u64 = 0x10;
    /// A Pygmy Tide Crawler (entry 2233), spawn 0x2a.
    const CRAB: u64 = 0xF130_0008_B900_002A;

    #[test]
    fn a_spell_hit_is_written_as_era_writes_it() {
        let event = Event {
            subevent: "SPELL_DAMAGE",
            source: unit(ME, "Zaphot", 0x511),
            dest: unit(CRAB, "Pygmy Tide Crawler", 0xa48),
            spell: Some((5176, Some("Wrath".into()))),
            values: vec![
                V::Int(5176),
                V::Str("Wrath".into()),
                V::Int(8),
                V::Int(31),
                V::Int(0),
                V::Int(8),
                V::Nil,
                V::Nil,
                V::Nil,
                V::Int(1),
                V::Nil,
                V::Nil,
                V::Nil,
            ],
            dest_health: None,
        };
        assert_eq!(
            line(&event),
            "SPELL_DAMAGE,Player-0-00000010,\"Zaphot-Tortoise\",0x511,0x0,\
             Creature-0-0-1-0-2233-000000002A,\"Pygmy Tide Crawler\",0xa48,0x0,\
             5176,\"Wrath\",0x8,31,31,-1,8,0,0,0,1,nil,nil,ST"
        );
    }

    #[test]
    fn a_death_and_a_heal_follow_era() {
        let died = Event {
            subevent: "UNIT_DIED",
            source: None,
            dest: unit(CRAB, "Pygmy Tide Crawler", 0xa48),
            spell: None,
            values: vec![V::Int(-1), V::Int(0)],
            dest_health: None,
        };
        assert_eq!(
            line(&died),
            "UNIT_DIED,0000000000000000,nil,0x80000000,0x0,\
             Creature-0-0-1-0-2233-000000002A,\"Pygmy Tide Crawler\",0xa48,0x0,0"
        );
        let energize = Event {
            subevent: "SPELL_ENERGIZE",
            source: unit(ME, "Zaphot", 0x511),
            dest: unit(ME, "Zaphot", 0x511),
            spell: Some((29166, Some("Innervate".into()))),
            values: vec![
                V::Int(29166),
                V::Str("Innervate".into()),
                V::Int(8),
                V::Int(40),
                V::Int(0),
                V::Nil,
            ],
            dest_health: None,
        };
        assert!(line(&energize).ends_with(",29166,\"Innervate\",0x8,40.0000,0.0000,0,1500"));
    }

    #[test]
    fn the_header_zone_and_stamp_lines() {
        assert_eq!(
            header(false, "1.12.1"),
            "COMBAT_LOG_VERSION,9,ADVANCED_LOG_ENABLED,0,BUILD_VERSION,1.12.1,PROJECT_ID,2"
        );
        assert_eq!(
            zone_change(1, "Darkshore \"x\"", 0),
            "ZONE_CHANGE,1,\"Darkshore \\\"x\\\"\",0"
        );
        assert_eq!(
            stamp([2025, 5, 24, 20, 40, 21], 890, -300),
            "5/24/2025 20:40:21.890-5  "
        );
        assert_eq!(
            stamp([2026, 12, 20, 9, 5, 1], 7, 60),
            "12/20/2026 09:05:01.007+1  "
        );
    }

    #[test]
    fn the_advanced_block_follows_era() {
        let facts = |guid: u64| {
            (guid == CRAB).then(|| Advanced {
                health: 40,
                max_health: 71,
                x: 6501.256,
                y: 461.5,
                facing: 1.5,
                level: 3,
                ..Default::default()
            })
        };
        let mut template = |guid: u64, _: Kind| packed_template(guid);
        let aoe = |_: u32| false;
        let max_power = |_: u64, _: i64| 0;
        let mut cx = Context {
            map: 1,
            realm: "",
            template: &mut template,
            aoe: &aoe,
            max_power: &max_power,
            advanced: Some(&facts),
        };
        let swing = Event {
            subevent: "SWING_DAMAGE",
            source: unit(ME, "Zaphot", 0x511),
            dest: unit(CRAB, "Pygmy Tide Crawler", 0xa48),
            spell: None,
            values: vec![V::Int(12), V::Int(0), V::Int(1)],
            dest_health: None,
        };
        let lines = pack(&swing, &mut cx);
        assert_eq!(lines.len(), 2);
        // The source, ourselves, is not in view here: a block of zeros.
        assert!(lines[0].contains(
            ",0000000000000000,0000000000000000,0,0,0,0,0,0,0,-1,0,0,0,0.00,0.00,0,0.0000,0,12,12,"
        ));
        assert!(lines[1].starts_with("SWING_DAMAGE_LANDED,"));
        assert!(lines[1].contains(
            ",Creature-0-0-1-0-2233-000000002A,0000000000000000,40,71,0,0,0,0,0,-1,0,0,0,\
             6501.26,461.50,0,1.5000,3,12,12,-1,1,"
        ));
    }

    #[test]
    fn a_zone_names_its_world_map_and_a_raid_none() {
        let darkshore = ui_map(1, 148).expect("Darkshore");
        assert_eq!(darkshore.id, 1439);
        // A zone with no map of its own takes its continent's.
        assert_eq!(ui_map(0, 25).map(|m| m.id), Some(1415));
        assert_eq!(ui_map(409, 2717), None);
        assert_eq!(
            map_change(ui_map(1, 1638).unwrap(), Some("Thunder Bluff")),
            "MAP_CHANGE,1456,\"Thunder Bluff\",-849.999939,-1545.833252,516.666626,-527.083313"
        );
    }

    #[test]
    fn an_emote_line_names_its_speaker_and_target_and_ends_with_the_text() {
        let mut template = |guid: u64, _: Kind| packed_template(guid);
        let aoe = |_: u32| false;
        let max_power = |_: u64, _: i64| 0;
        let mut cx = Context {
            map: 409,
            realm: "Tortoise",
            template: &mut template,
            aoe: &aoe,
            max_power: &max_power,
            advanced: None,
        };
        let boss = 0xF130_002E_6100_0A1B_u64;
        assert_eq!(
            emote(
                boss,
                "Ragnaros",
                7,
                Some("Zaphot"),
                "%s looks at %s\r\nwith rage!",
                &mut cx
            ),
            "EMOTE,Creature-0-0-409-0-11873-0000000A1B,\"Ragnaros\",Player-0-00000007,\"Zaphot\",\
             Ragnaros looks at %s  with rage!"
        );
        assert_eq!(
            emote(0, "Majordomo", 0, None, "Hm, \"quoted\"", &mut cx),
            "EMOTE,0000000000000000,\"Majordomo\",0000000000000000,nil,Hm, \"quoted\""
        );
    }

    #[test]
    fn a_combatant_line_has_eras_fields() {
        let mut template = |guid: u64, _: Kind| packed_template(guid);
        let aoe = |_: u32| false;
        let max_power = |_: u64, _: i64| 0;
        let mut cx = Context {
            map: 1,
            realm: "Tortoise",
            template: &mut template,
            aoe: &aoe,
            max_power: &max_power,
            advanced: None,
        };
        let mut gear = vec![None; 19];
        gear[0] = Some(Gear {
            item: 16900,
            level: 76,
            permanent: 2543,
            temporary: 0,
        });
        gear[3] = Some(Gear {
            item: 45,
            level: 0,
            permanent: 0,
            temporary: 0,
        });
        let c = Combatant {
            guid: ME,
            faction: 1,
            stats: [40, 50, 60, 70, 80],
            armor: 900,
            talents: [5, 0, 11],
            gear,
            auras: vec![(ME, 1126), (0, 467)],
        };
        let line = combatant_info(&c, &mut cx);
        assert_eq!(
            line,
            format!(
                "COMBATANT_INFO,Player-0-00000010,1,40,50,60,70,80{},900,0,(5,0,11),(),[\
                 (16900,76,(2543,0,0),(),()),(0,0,(),(),()),(0,0,(),(),()),(45,0,(),(),()),{}\
                 (0,0,(),(),())],[Player-0-00000010,1126,1,0000000000000000,467,1],0,0,()",
                ",0".repeat(15),
                "(0,0,(),(),()),".repeat(14)
            )
        );
        // Era's line has 32 top-level fields.
        let mut depth = 0;
        let fields = 1 + line
            .chars()
            .filter(|ch| {
                match ch {
                    '(' | '[' => depth += 1,
                    ')' | ']' => depth -= 1,
                    _ => {}
                }
                *ch == ',' && depth == 0
            })
            .count();
        assert_eq!(fields, 32);
    }

    #[test]
    fn an_encounter_writes_its_lines_into_the_file_with_its_start() {
        use benilla_ui::script::pfui_host::units::encounter::FileLine;
        let boss = (0xF130u64 << 48) | (11502u64 << 24) | 7;
        let start = || FileLine::Start {
            boss,
            creature: 11502,
            group_size: 38,
            group: vec![ME],
        };
        let name = |g: u64| (g == boss).then(|| "Ragnaros".to_string());
        let died = Event {
            subevent: "UNIT_DIED",
            source: None,
            dest: unit(boss, "Ragnaros", 0xa48),
            spell: None,
            values: Vec::new(),
            dest_health: None,
        };
        let kinds = |f: &Feed| -> Vec<String> {
            f.events
                .iter()
                .map(|(_, e)| match e {
                    Fed::Event(e) => e.subevent.to_string(),
                    Fed::Start(e) => encounter_start(e, difficulty(2, e.group_size), 409),
                    Fed::End(e, s) => encounter_end(e, difficulty(2, e.group_size), *s),
                })
                .collect()
        };

        // A start while the file is closed: no line, and no end for it later.
        let mut feed = Feed::default();
        feed.encounter_lines(vec![start()], &name, false);
        feed.open = true;
        feed.encounter_lines(vec![FileLine::End { success: false }], &name, false);
        assert!(feed.events.is_empty());

        // Open: the start, then a kill's end before the boss's death.
        feed.encounter_lines(vec![start()], &name, false);
        feed.events.push((SystemTime::now(), Fed::Event(died)));
        feed.encounter_lines(vec![FileLine::End { success: true }], &name, true);
        assert_eq!(
            kinds(&feed),
            [
                "ENCOUNTER_START,11502,\"Ragnaros\",9,38,409,2",
                "ENCOUNTER_END,11502,\"Ragnaros\",9,38,1",
                "UNIT_DIED",
            ]
        );

        // Closing drops the start an end would need.
        feed.events.clear();
        feed.encounter_lines(vec![start()], &name, false);
        feed.close();
        feed.open = true;
        feed.encounter_lines(vec![FileLine::End { success: false }], &name, false);
        assert!(feed.events.is_empty());

        assert_eq!(difficulty(2, 20), 148);
        assert_eq!(difficulty(1, 5), 1);
        assert_eq!(difficulty(0, 5), 0);
    }
}
