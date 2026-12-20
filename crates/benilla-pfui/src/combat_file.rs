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

fn guid_part(line: &mut String, guid: u64, cx: &mut Context) {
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

/// The event's line, without the stamp.
pub fn pack(event: &Event, cx: &mut Context) -> String {
    let subevent = event.subevent;
    let mut line = subevent.to_string();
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

/// The events the file writer takes, with when each was recorded. Filled only while the file is
/// open, so a client that does not log keeps nothing.
#[derive(Default)]
pub struct Feed {
    pub open: bool,
    pub events: Vec<(SystemTime, Event)>,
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
        };
        pack(event, &mut cx)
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
}
