//! ClassicAPI's server-side aura duration modifiers (`aura/Source.cpp`, `turtle/DurationMods.cpp`):
//! a server mechanic that changes the remaining time of a caster's aura on another unit sends the
//! observing caster nothing, but the triggering cast's spell-go is seen, so a rule mirrors the edit.
//!
//! A rule's trigger is an exact spell ID, or a SpellFamilyName plus a school index (below 0 for any
//! school); the aura it edits is the caster's aura on each unit the cast hit whose spell has the
//! rule's SpellFamilyName and overlaps its SpellFamilyFlags mask and/or has its SpellIconID (a zero
//! mask or icon drops that half; both zero is refused). The edit is `refresh` (back to the full
//! duration), `reduce` (by the value, unless that reaches the end), `set` (to the value) or
//! `remove` (left to the aura's removal, which the descriptor reports).
//!
//! Addons register family/school rules with
//! `C_UnitAuras.RegisterAuraDurationModifierByTrigger(triggerFamily, triggerSchool,
//! affectedFamily, affectedFamilyFlags, affectedIcon, op [, valueSeconds [, requiredSpellID]])`,
//! which answers whether the rule was taken (at most 128). A rule with a required spell does
//! nothing while the player does not know it, read at each trigger, so a talent gate follows a
//! respec with no new registration.
//! The host adds Turtle's built-in exact-ID rules ([`TURTLE`]) and applies every rule at a spell-go,
//! to the combat log's instance table, which the aura getters read.
//!
//! Follows ClassicAPI's `aura/Source.cpp`, `turtle/DurationMods.cpp`.

use mlua::{Lua, Value};

const MAX_RULES: usize = 128;

/// What a rule does to the aura it matches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Refresh,
    /// Shave this many seconds off the remaining time.
    Reduce(f64),
    /// Set the duration and the remaining time to this many seconds.
    Set(f64),
    Remove,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rule {
    /// The exact trigger; 0 matches by [`Self::trigger_family`] and [`Self::trigger_school`].
    pub trigger_spell: u32,
    pub trigger_family: u32,
    /// The trigger's school index; below 0 for any school.
    pub trigger_school: i32,
    pub family: u32,
    pub mask: u64,
    pub icon: u32,
    pub op: Op,
    /// A spell the player must know when the trigger lands; 0 for none.
    pub required_spell: u32,
}

/// The Spell.dbc facts a rule reads: SpellFamilyName, SpellFamilyFlags, SpellIconID, School.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Facts {
    pub family: u32,
    pub flags: u64,
    pub icon: u32,
    pub school: u32,
}

impl Rule {
    /// Whether the rule is live: no required spell, or one `knows` answers for.
    pub fn live(&self, knows: impl Fn(u32) -> bool) -> bool {
        self.required_spell == 0 || knows(self.required_spell)
    }

    pub fn triggered_by(&self, spell: u32, facts: Option<Facts>) -> bool {
        if self.trigger_spell != 0 {
            return self.trigger_spell == spell;
        }
        facts.is_some_and(|f| {
            f.family == self.trigger_family
                && (self.trigger_school < 0 || f.school as i32 == self.trigger_school)
        })
    }

    pub fn affects(&self, facts: Option<Facts>) -> bool {
        facts.is_some_and(|f| {
            f.family == self.family
                && (self.mask == 0 || f.flags & self.mask != 0)
                && (self.icon == 0 || f.icon == self.icon)
        })
    }
}

/// `SpellFamilyName`s of the built-in rules.
const WARLOCK: u32 = 5;
const HUNTER: u32 = 9;
const SHAMAN: u32 = 11;

/// Turtle WoW's built-in rules: Conflagrate shaves 3 s off Immolate (Turtle keeps it ticking),
/// Molten Blast refreshes Flame Shock, and Bestial Wrath sets Scent of Blood to its own duration
/// (`bestial_wrath` seconds, from Bestial Wrath's record).
pub fn turtle(bestial_wrath: f64) -> Vec<Rule> {
    let exact = |trigger_spell, family, mask, icon, op| Rule {
        trigger_spell,
        trigger_family: 0,
        trigger_school: -1,
        family,
        mask,
        icon,
        op,
        required_spell: 0,
    };
    let mut rules = Vec::new();
    for id in [17962, 18930, 18931, 18932] {
        rules.push(exact(id, WARLOCK, 0x4, 0, Op::Reduce(3.0)));
    }
    for id in 36916..=36921 {
        rules.push(exact(id, SHAMAN, 0x1000_0000, 0, Op::Refresh));
    }
    rules.push(exact(19574, HUNTER, 0, 2245, Op::Set(bestial_wrath)));
    rules
}

/// [`turtle`]'s Bestial Wrath, for the host to read its duration.
pub const BESTIAL_WRATH: u32 = 19574;

#[derive(Default)]
struct Rules(Vec<Rule>);

/// The rules addons registered, in order.
pub fn registered(lua: &Lua) -> Vec<Rule> {
    lua.app_data_ref::<Rules>()
        .map(|r| r.0.clone())
        .unwrap_or_default()
}

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Integer(n) => Some(*n as f64),
        Value::Number(n) => Some(*n),
        // Lua coerces a numeric string where a number is asked.
        Value::String(s) => s.to_str().ok()?.trim().parse().ok(),
        _ => None,
    }
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Rules::default());
    let api: mlua::Table = lua.globals().get("C_UnitAuras")?;
    api.set(
        "RegisterAuraDurationModifierByTrigger",
        lua.create_function(|lua, args: mlua::Variadic<Value>| {
            let at = |i: usize| args.get(i).unwrap_or(&Value::Nil);
            let nums: Option<Vec<f64>> = (0..5).map(|i| number(at(i))).collect();
            // The op is any string, a number included (`lua_isstring`); only the four names
            // count.
            let op = match at(5) {
                Value::String(op) => Some(op.to_string_lossy()),
                Value::Integer(_) | Value::Number(_) => Some(String::new()),
                _ => None,
            };
            let (Some(nums), Some(op)) = (nums, op) else {
                return Err(mlua::Error::runtime(
                    "Usage: C_UnitAuras.RegisterAuraDurationModifierByTrigger(triggerFamily, \
                     triggerSchool, affectedFamily, affectedFamilyFlags, affectedIcon, op[, \
                     valueSeconds[, requiredSpellID]])",
                ));
            };
            let value = number(at(6)).unwrap_or(0.0);
            let op = match op.to_ascii_lowercase().as_str() {
                "refresh" => Op::Refresh,
                "reduce" => Op::Reduce(value),
                "set" => Op::Set(value),
                "remove" => Op::Remove,
                _ => return Ok(false),
            };
            let rule = Rule {
                trigger_spell: 0,
                trigger_family: nums[0] as u32,
                trigger_school: nums[1] as i32,
                family: nums[2] as u32,
                mask: nums[3] as u64,
                icon: nums[4] as u32,
                op,
                required_spell: number(at(7)).map_or(0, |id| id as u32),
            };
            if rule.trigger_family == 0 || (rule.mask == 0 && rule.icon == 0) {
                return Ok(false);
            }
            let Some(mut rules) = lua.app_data_mut::<Rules>() else {
                return Ok(false);
            };
            // An identical trigger and aura replaces that rule's op, value and gate.
            if let Some(same) = rules.0.iter_mut().find(|r| {
                (r.trigger_spell, r.trigger_family, r.trigger_school)
                    == (rule.trigger_spell, rule.trigger_family, rule.trigger_school)
                    && (r.family, r.mask, r.icon) == (rule.family, rule.mask, rule.icon)
            }) {
                *same = rule;
                return Ok(true);
            }
            if rules.0.len() >= MAX_RULES {
                return Ok(false);
            }
            rules.0.push(rule);
            Ok(true)
        })?,
    )?;
    lua.set_app_data(ComboDurations::default());
    api.set(
        "RegisterComboDuration",
        lua.create_function(|lua, args: mlua::Variadic<Value>| {
            let at = |i: usize| args.get(i).unwrap_or(&Value::Nil);
            let (Some(spell), Some(base), Some(max)) =
                (number(at(0)), number(at(1)), number(at(2)))
            else {
                return Err(mlua::Error::runtime(
                    "Usage: C_UnitAuras.RegisterComboDuration(spellID, baseSeconds, maxSeconds)",
                ));
            };
            let (spell, base, max) = (spell as u32, (base * 1000.0) as i32, (max * 1000.0) as i32);
            if spell == 0 || base < 0 || max <= 0 {
                return Ok(false);
            }
            let Some(mut combos) = lua.app_data_mut::<ComboDurations>() else {
                return Ok(false);
            };
            if let Some(entry) = combos.0.iter_mut().find(|(id, _)| *id == spell) {
                entry.1 = (base, max);
                return Ok(true);
            }
            if combos.0.len() >= MAX_COMBO_DURATIONS {
                return Ok(false);
            }
            combos.0.push((spell, (base, max)));
            Ok(true)
        })?,
    )
}

/// `kMaxOverrides` (`aura/ComboDuration.cpp`).
const MAX_COMBO_DURATIONS: usize = 64;

/// `C_UnitAuras.RegisterComboDuration`'s overrides: a finisher's milliseconds at zero and at five
/// combo points, by spell.
#[derive(Default)]
struct ComboDurations(Vec<(u32, (i32, i32))>);

/// The registered `(base, max)` milliseconds of `spell`'s combo-point duration.
pub fn combo_override(lua: &Lua, spell: u32) -> Option<(i32, i32)> {
    let combos = lua.app_data_ref::<ComboDurations>()?;
    combos
        .0
        .iter()
        .find(|(id, _)| *id == spell)
        .map(|(_, v)| *v)
}

/// Turtle's reworked Rip (`turtle/ComboDuration.cpp`): its `SpellDuration.dbc` row is missing
/// from the client's data, so its milliseconds at zero and five points are known values,
/// consulted only for a dangling row.
pub fn turtle_dangling_combo(spell: u32) -> Option<(i32, i32)> {
    matches!(spell, 1079 | 9492 | 9493 | 9752 | 9894 | 9896).then_some((8000, 18000))
}

/// `TryComboScaledMs`'s formula: `base + (max - base) * points / 5`, for one to five points and
/// a row with a combo range (`base != max`); `None` where the regular duration stands.
pub fn combo_scaled_ms(base: i32, max: i32, points: u8) -> Option<i32> {
    if !(1..=5).contains(&points) || base < 0 || max <= 0 || base == max {
        return None;
    }
    let ms = base + (max - base) * i32::from(points) / 5;
    (ms > 0).then_some(ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `TryComboScaledMs`: a fifth of the range a point, from 1 to 5 points, only for a row with
    /// a range; Turtle's Rip from its known values.
    #[test]
    fn a_finisher_lasts_a_fifth_of_its_range_more_for_each_point() {
        assert_eq!(combo_scaled_ms(6000, 22000, 1), Some(9200));
        assert_eq!(combo_scaled_ms(6000, 22000, 5), Some(22000));
        assert_eq!(combo_scaled_ms(6000, 22000, 0), None, "no points");
        assert_eq!(combo_scaled_ms(6000, 22000, 6), None);
        assert_eq!(combo_scaled_ms(12000, 12000, 3), None, "no range");
        assert_eq!(combo_scaled_ms(-1, 12000, 3), None, "infinite");
        let (base, max) = turtle_dangling_combo(9896).unwrap();
        assert_eq!(combo_scaled_ms(base, max, 3), Some(14000));
        assert_eq!(turtle_dangling_combo(1943), None);
    }

    /// `C_UnitAuras.RegisterComboDuration`: seconds in, a repeat replaces, nonsense is refused,
    /// a missing number raises.
    #[test]
    fn a_registered_combo_duration_replaces_and_refuses_as_the_dll_does() {
        let script = benilla_ui::script::UiScript::new().unwrap();
        let lua = script.lua();
        lua.globals()
            .set("C_UnitAuras", lua.create_table().unwrap())
            .unwrap();
        install(lua).unwrap();
        script
            .run(
                r#"local R = C_UnitAuras.RegisterComboDuration
          assert(R(1943, 6, 22) == true)
          assert(R(1943, 8, "16") == true)
          assert(R(0, 6, 22) == false and R(5, -1, 22) == false and R(5, 6, 0) == false)
          assert(not pcall(R, 1943, 6))"#,
            )
            .unwrap();
        assert_eq!(combo_override(lua, 1943), Some((8000, 16000)));
        assert_eq!(combo_override(lua, 5), None);
    }

    #[test]
    fn a_rule_with_a_required_spell_is_live_only_while_it_is_known() {
        let rule = Rule {
            trigger_spell: 0,
            trigger_family: 6,
            trigger_school: 5,
            family: 6,
            mask: 0x400_0000,
            icon: 9,
            op: Op::Refresh,
            required_spell: 15334,
        };
        assert!(rule.live(|id| id == 15334));
        assert!(!rule.live(|_| false));
        assert!(Rule {
            required_spell: 0,
            ..rule
        }
        .live(|_| false));
    }
}
