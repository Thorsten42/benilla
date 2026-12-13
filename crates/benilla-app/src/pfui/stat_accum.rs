//! ClassicAPI's item stat sums: an item record's stat slots, armor, resistances and block value,
//! its on-equip spells' auras, its random suffix's enchants and its applied enchants, each summed
//! under the stat's global string key. `GetSpellBonusHealing` reads the healing key off every
//! worn item; the healing auras of buffs, set bonuses and passive spells go through
//! [`healing_auras`].
//!
//! Follows ClassicAPI's `item/StatAccum.cpp` and `spell/BonusDamage.cpp`.

use benilla_formats::{EnchantCatalog, RandomPropertyCatalog, SpellCatalog, SpellDisplay};
use benilla_protocol::ItemInfo;

/// Every key a sum is kept under, in the DLL's order.
pub(crate) const KEYS: [&str; 39] = [
    "ITEM_MOD_MANA_SHORT",
    "ITEM_MOD_HEALTH_SHORT",
    "ITEM_MOD_AGILITY_SHORT",
    "ITEM_MOD_STRENGTH_SHORT",
    "ITEM_MOD_INTELLECT_SHORT",
    "ITEM_MOD_SPIRIT_SHORT",
    "ITEM_MOD_STAMINA_SHORT",
    "RESISTANCE0_NAME",
    "RESISTANCE1_NAME",
    "RESISTANCE2_NAME",
    "RESISTANCE3_NAME",
    "RESISTANCE4_NAME",
    "RESISTANCE5_NAME",
    "RESISTANCE6_NAME",
    "ITEM_MOD_ATTACK_POWER_SHORT",
    "ITEM_MOD_RANGED_ATTACK_POWER_SHORT",
    "ITEM_MOD_CRIT_MELEE_RATING",
    "ITEM_MOD_CRIT_RANGED_RATING",
    "ITEM_MOD_HIT_MELEE_RATING",
    "ITEM_MOD_HIT_RANGED_RATING",
    "ITEM_MOD_HIT_SPELL_RATING",
    "ITEM_MOD_CRIT_SPELL_RATING",
    "ITEM_MOD_SPELL_DAMAGE_DONE_SHORT",
    "ITEM_MOD_HOLY_SPELL_DAMAGE_DONE_SHORT",
    "ITEM_MOD_FIRE_SPELL_DAMAGE_DONE_SHORT",
    "ITEM_MOD_NATURE_SPELL_DAMAGE_DONE_SHORT",
    "ITEM_MOD_FROST_SPELL_DAMAGE_DONE_SHORT",
    "ITEM_MOD_SHADOW_SPELL_DAMAGE_DONE_SHORT",
    "ITEM_MOD_ARCANE_SPELL_DAMAGE_DONE_SHORT",
    "ITEM_MOD_SPELL_HEALING_DONE_SHORT",
    "ITEM_MOD_SPELL_PENETRATION",
    "ITEM_MOD_ARMOR_PENETRATION_RATING",
    "ITEM_MOD_MANA_REGENERATION",
    "ITEM_MOD_HEALTH_REGEN",
    "ITEM_MOD_DEFENSE_SKILL_RATING",
    "ITEM_MOD_DODGE_RATING",
    "ITEM_MOD_PARRY_RATING",
    "ITEM_MOD_BLOCK_RATING",
    "ITEM_MOD_BLOCK_VALUE",
];

/// The healing key, [`KEYS`]' aura 135 sum.
pub(crate) const HEALING: &str = "ITEM_MOD_SPELL_HEALING_DONE_SHORT";

/// Resistance school `0..=6` (armor first) to its key.
fn resist_key(school: i64) -> Option<&'static str> {
    usize::try_from(school)
        .ok()
        .filter(|&s| s <= 6)
        .map(|s| KEYS[7 + s])
}

/// A record's `ItemModType` stat slot to its key: 0 mana, 1 health, 3 agility, 4 strength,
/// 5 intellect, 6 spirit, 7 stamina.
fn item_mod_key(ty: u32) -> Option<&'static str> {
    match ty {
        0 => Some(KEYS[0]),
        1 => Some(KEYS[1]),
        3..=7 => Some(KEYS[ty as usize - 1]),
        _ => None,
    }
}

/// `SPELL_AURA_MOD_STAT`'s `UnitStat` misc value to its key: strength, agility, stamina,
/// intellect, spirit.
fn unit_stat_key(stat: i32) -> Option<&'static str> {
    match stat {
        0 => Some(KEYS[3]),
        1 => Some(KEYS[2]),
        2 => Some(KEYS[6]),
        3 => Some(KEYS[4]),
        4 => Some(KEYS[5]),
        _ => None,
    }
}

/// The magic school bits of a school mask.
const MAGIC_SCHOOLS: i32 = 0x7e;

/// The sums of one walk, one per key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StatAccum {
    values: [i64; KEYS.len()],
}

impl Default for StatAccum {
    fn default() -> Self {
        Self {
            values: [0; KEYS.len()],
        }
    }
}

/// The tables a walk reads beside the record.
#[derive(Clone, Copy)]
pub(crate) struct StatTables<'a> {
    pub(crate) spells: &'a SpellCatalog,
    pub(crate) enchants: Option<&'a EnchantCatalog>,
    pub(crate) random_properties: Option<&'a RandomPropertyCatalog>,
}

impl StatAccum {
    fn add(&mut self, key: Option<&'static str>, value: i64) {
        if let Some(i) = key.and_then(|k| KEYS.iter().position(|&x| x == k)) {
            self.values[i] += value;
        }
    }

    /// The sum under `key`; 0 for a key no source wrote.
    pub(crate) fn value(&self, key: &str) -> i64 {
        KEYS.iter()
            .position(|&k| k == key)
            .map_or(0, |i| self.values[i])
    }

    /// Takes `other`'s sums off, key by key: a delta's second item.
    pub(crate) fn subtract(&mut self, other: &StatAccum) {
        for (value, taken) in self.values.iter_mut().zip(other.values) {
            *value -= taken;
        }
    }

    /// Every key whose sum is not 0, in [`KEYS`]' order.
    pub(crate) fn nonzero(&self) -> impl Iterator<Item = (&'static str, i64)> + '_ {
        KEYS.iter()
            .zip(self.values)
            .filter(|(_, v)| *v != 0)
            .map(|(k, v)| (*k, v))
    }

    /// The record's stored values and its on-equip spells (trigger 1); on-use and on-hit spells
    /// are no stats.
    pub(crate) fn record(&mut self, info: &ItemInfo, tables: StatTables<'_>) {
        for &(ty, value) in &info.stats {
            self.add(item_mod_key(ty), i64::from(value));
        }
        self.add(Some(KEYS[7]), i64::from(info.armor as i32));
        for (school, &value) in info.resistances.iter().enumerate() {
            self.add(Some(KEYS[8 + school]), i64::from(value));
        }
        self.add(Some("ITEM_MOD_BLOCK_VALUE"), i64::from(info.block as i32));
        for spell in info.spells.iter().filter(|s| s.trigger == 1) {
            if let Some(d) = tables.spells.get(spell.spell_id) {
                self.spell_auras(d);
            }
        }
    }

    /// A spell's stat auras, each effect's `base points + base dice`.
    pub(crate) fn spell_auras(&mut self, d: &SpellDisplay) {
        // A "+N attack power" spell carries the melee aura and the ranged one with the same
        // value; the ranged key counts only for a ranged-only spell.
        let melee_ap = d.effect_apply_aura.contains(&99);
        for i in 0..3 {
            let v = i64::from(d.effect_base_points[i]) + i64::from(d.effect_base_dice[i]);
            let misc = d.effect_misc_value[i];
            match d.effect_apply_aura[i] {
                29 => self.add(unit_stat_key(misc), v),
                34 => self.add(Some("ITEM_MOD_HEALTH_SHORT"), v),
                35 if misc == 0 => self.add(Some("ITEM_MOD_MANA_SHORT"), v),
                22 => {
                    for school in 0..=6 {
                        if misc & (1 << school) != 0 {
                            self.add(resist_key(school), v);
                        }
                    }
                }
                99 => self.add(Some("ITEM_MOD_ATTACK_POWER_SHORT"), v),
                124 if !melee_ap => self.add(Some("ITEM_MOD_RANGED_ATTACK_POWER_SHORT"), v),
                52 => {
                    self.add(Some("ITEM_MOD_CRIT_MELEE_RATING"), v);
                    self.add(Some("ITEM_MOD_CRIT_RANGED_RATING"), v);
                }
                54 => {
                    self.add(Some("ITEM_MOD_HIT_MELEE_RATING"), v);
                    self.add(Some("ITEM_MOD_HIT_RANGED_RATING"), v);
                }
                55 => self.add(Some("ITEM_MOD_HIT_SPELL_RATING"), v),
                57 | 71 => self.add(Some("ITEM_MOD_CRIT_SPELL_RATING"), v),
                47 => self.add(Some("ITEM_MOD_PARRY_RATING"), v),
                49 => self.add(Some("ITEM_MOD_DODGE_RATING"), v),
                51 => self.add(Some("ITEM_MOD_BLOCK_RATING"), v),
                13 => {
                    let magic = misc & MAGIC_SCHOOLS;
                    if magic == MAGIC_SCHOOLS {
                        self.add(Some("ITEM_MOD_SPELL_DAMAGE_DONE_SHORT"), v);
                    } else {
                        for school in 1..=6usize {
                            if magic & (1 << school) != 0 {
                                self.add(Some(KEYS[22 + school]), v);
                            }
                        }
                    }
                }
                135 => self.add(Some(HEALING), v),
                // Stored negative: it lowers the target's resistance.
                123 => {
                    if misc & 1 != 0 {
                        self.add(Some("ITEM_MOD_ARMOR_PENETRATION_RATING"), -v);
                    }
                    if misc & MAGIC_SCHOOLS != 0 {
                        self.add(Some("ITEM_MOD_SPELL_PENETRATION"), -v);
                    }
                }
                85 if misc == 0 => self.add(Some("ITEM_MOD_MANA_REGENERATION"), v),
                161 => self.add(Some("ITEM_MOD_HEALTH_REGEN"), v),
                158 => self.add(Some("ITEM_MOD_BLOCK_VALUE"), v),
                // Skill line 95, Defense.
                30 if misc == 95 => self.add(Some("ITEM_MOD_DEFENSE_SKILL_RATING"), v),
                _ => {}
            }
        }
    }

    /// An applied enchant's three effects: type 3 an equip spell, 4 a resistance (the argument
    /// the school, 0 armor), 5 a stat (the argument an `ItemModType`); procs, weapon damage,
    /// totems and use spells are no stats.
    pub(crate) fn enchant(&mut self, id: u32, tables: StatTables<'_>) {
        let Some(effects) = tables.enchants.and_then(|e| e.effects(id)) else {
            return;
        };
        for effect in effects {
            match effect.kind {
                3 => {
                    if let Some(d) = tables.spells.get(effect.arg) {
                        self.spell_auras(d);
                    }
                }
                4 => self.add(resist_key(i64::from(effect.arg)), i64::from(effect.amount)),
                5 => self.add(item_mod_key(effect.arg), i64::from(effect.amount)),
                _ => {}
            }
        }
    }

    /// A random suffix's five enchants.
    pub(crate) fn random_suffix(&mut self, id: i32, tables: StatTables<'_>) {
        // Deviation: `RandomPropertyCatalog` holds only the rows with a suffix name (the name
        // formatter's), so a nameless row's enchants are not summed; the DLL reads every row.
        let Some(row) = tables.random_properties.and_then(|p| p.get(id)) else {
            return;
        };
        for &enchant in &row.enchants {
            self.enchant(enchant, tables);
        }
    }
}

/// The record's damage per second: each damage slot's mean over the swing delay in seconds; 0
/// without a delay or without damage.
pub(crate) fn dps(info: &ItemInfo) -> f64 {
    if info.delay_ms == 0 {
        return 0.0;
    }
    let total: f64 = info
        .damages
        .iter()
        .map(|d| (f64::from(d.min) + f64::from(d.max)) * 0.5)
        .sum();
    if total <= 0.0 {
        return 0.0;
    }
    total / (f64::from(info.delay_ms) / 1000.0)
}

/// `SPELL_AURA_MOD_HEALING_DONE`.
const AURA_HEALING_DONE: u32 = 135;
/// `SPELL_AURA_MOD_SPELL_HEALING_OF_STAT_PERCENT`, of Spirit.
const AURA_HEALING_OF_SPIRIT: u32 = 175;
/// Turtle's healing of armor percent (Ironclad).
const AURA_HEALING_OF_ARMOR: u32 = 199;

/// The healing a spell's auras add for a player with `spirit` and `armor`: the flat healing aura
/// at its amount, the Spirit conversion at `spirit × amount / 100`, and on Turtle the armor one
/// likewise. `passive_only` skips a spell without the passive attribute, as the known-spell pass
/// asks, so a known buff not on the player adds nothing.
pub(crate) fn healing_auras(d: &SpellDisplay, spirit: i64, armor: i64, passive_only: bool) -> i64 {
    const ATTR_PASSIVE: u32 = 0x40;
    if passive_only && d.attributes & ATTR_PASSIVE == 0 {
        return 0;
    }
    (0..3)
        .map(|i| {
            let amount = i64::from(d.effect_base_points[i]) + i64::from(d.effect_base_dice[i]);
            match d.effect_apply_aura[i] {
                AURA_HEALING_DONE => amount,
                AURA_HEALING_OF_SPIRIT => spirit * amount / 100,
                AURA_HEALING_OF_ARMOR if cfg!(feature = "pfui-turtle") => armor * amount / 100,
                _ => 0,
            }
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use benilla_formats::{EnchantCatalog, RandomProperty, RandomPropertyCatalog, SpellCatalog};
    use benilla_protocol::messages::{ItemDamage, ItemSpellEntry};

    use super::*;

    fn aura(id: u32, aura: u32, misc: i32, base: i32) -> (u32, SpellDisplay) {
        let mut d = SpellDisplay::default();
        d.effect_apply_aura[0] = aura;
        d.effect_misc_value[0] = misc;
        d.effect_base_points[0] = base;
        d.effect_base_dice[0] = 1;
        (id, d)
    }

    fn equip(spell_id: u32, trigger: u32) -> ItemSpellEntry {
        ItemSpellEntry {
            index: 0,
            spell_id,
            trigger,
            charges: 0,
            cooldown_ms: -1,
            category: 0,
            category_cooldown_ms: -1,
        }
    }

    /// The record's slots, its equip spell (base points plus base dice) and its resistances
    /// sum under their keys; an on-use spell adds nothing, and a delta takes the second item off.
    #[test]
    fn a_record_sums_its_slots_and_equip_spells_only() {
        let spells = SpellCatalog::from_displays(HashMap::from([
            aura(1, 135, 0, 21),
            aura(2, 13, 0x7e, 9),
            aura(3, 135, 0, 99),
        ]));
        let tables = StatTables {
            spells: &spells,
            enchants: None,
            random_properties: None,
        };
        let mut info = crate::items::test_template("Robe");
        info.stats = vec![(6, 12), (7, 8)];
        info.armor = 70;
        info.resistances = [0, 5, 0, 0, 0, 0];
        info.spells = vec![equip(1, 1), equip(2, 1), equip(3, 0)];
        let mut accum = StatAccum::default();
        accum.record(&info, tables);
        assert_eq!(accum.value(HEALING), 22);
        assert_eq!(accum.value("ITEM_MOD_SPELL_DAMAGE_DONE_SHORT"), 10);
        assert_eq!(accum.value("ITEM_MOD_SPIRIT_SHORT"), 12);
        assert_eq!(accum.value("ITEM_MOD_STAMINA_SHORT"), 8);
        assert_eq!(accum.value("RESISTANCE0_NAME"), 70);
        assert_eq!(accum.value("RESISTANCE2_NAME"), 5);
        let mut other = StatAccum::default();
        other.record(&crate::items::test_template("Shirt"), tables);
        accum.subtract(&other);
        assert_eq!(accum.value(HEALING), 22);
    }

    /// A suffix's enchants and an applied one: an equip spell, a resistance and a stat.
    #[test]
    fn enchants_and_suffixes_add_their_three_effect_kinds() {
        use benilla_formats::EnchantEffect;
        let spells = SpellCatalog::from_displays(HashMap::from([aura(7, 135, 0, 43)]));
        let effect = |kind, amount, arg| EnchantEffect { kind, amount, arg };
        let enchants = EnchantCatalog::from_rows(HashMap::new(), HashMap::new(), HashMap::new())
            .with_effects(HashMap::from([
                (
                    100,
                    [
                        effect(3, 0, 7),
                        EnchantEffect::default(),
                        EnchantEffect::default(),
                    ],
                ),
                (
                    101,
                    [effect(4, 10, 3), effect(5, 6, 5), EnchantEffect::default()],
                ),
            ]));
        let props = RandomPropertyCatalog::from_rows(HashMap::from([(
            9,
            RandomProperty {
                suffix: "of Healing".into(),
                enchants: [100, 0, 0, 0, 0],
            },
        )]));
        let tables = StatTables {
            spells: &spells,
            enchants: Some(&enchants),
            random_properties: Some(&props),
        };
        let mut accum = StatAccum::default();
        accum.random_suffix(9, tables);
        accum.enchant(101, tables);
        assert_eq!(accum.value(HEALING), 44);
        assert_eq!(accum.value("RESISTANCE3_NAME"), 10);
        assert_eq!(accum.value("ITEM_MOD_INTELLECT_SHORT"), 6);
    }

    /// A weapon's damage per second over its delay; none without one.
    #[test]
    fn dps_is_the_mean_damage_over_the_delay() {
        let mut info = crate::items::test_template("Mace");
        info.damages = vec![ItemDamage {
            min: 10.0,
            max: 20.0,
            school: 0,
        }];
        info.delay_ms = 2000;
        assert!((dps(&info) - 7.5).abs() < 1e-9);
        info.delay_ms = 0;
        assert_eq!(dps(&info), 0.0);
    }

    /// The healing auras: flat, Spirit's percent, and the passive gate.
    #[test]
    fn healing_auras_count_flat_and_spirit_and_gate_on_passive() {
        let (_, flat) = aura(1, 135, 0, 9);
        let (_, spirit) = aura(2, 175, 0, 24);
        assert_eq!(healing_auras(&flat, 100, 0, false), 10);
        assert_eq!(healing_auras(&spirit, 200, 0, false), 50);
        assert_eq!(healing_auras(&spirit, 200, 0, true), 0);
        let (_, mut passive) = aura(2, 175, 0, 24);
        passive.attributes = 0x40;
        assert_eq!(healing_auras(&passive, 200, 0, true), 50);
    }
}
