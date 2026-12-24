//! The host's half of Nampower's record getters ([`benilla_pfui::nampower_records`]): an item's
//! record off the item cache, a unit's descriptor or its group record, and the active player's
//! spell modifiers, durations and bonus damage, each read at the call.
//!
//! Follows Nampower's `items.cpp`, `unit_scripts.cpp`, `spell_scripts.cpp`.

use benilla_pfui::nampower_records::{
    query::{Duration, Item, Modifier, SpellPower, Unit, UnitRecord},
    Record, ITEM_WORDS, UNIT_WORDS,
};
use benilla_protocol::messages::{ItemInfo, PartyMemberStatsInfo};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use crate::query_cache::Ask;

/// Every input optional, so a harness without one keeps the other answers.
#[derive(SystemParam)]
pub(crate) struct NampowerLive<'w, 's> {
    items: Option<Res<'w, crate::items::Items>>,
    commands: Option<Res<'w, crate::net::NetCommands>>,
    spells: Option<Res<'w, crate::ui_action::Spells>>,
    mods: Option<Res<'w, crate::spell::SpellModifiers>>,
    skill_lines: Option<Res<'w, crate::ui_spellbook::SkillLines>>,
    index: Option<Res<'w, crate::net::GuidIndex>>,
    group: Option<Res<'w, crate::ui_party::GroupState>>,
    stores: Query<'w, 's, &'static crate::net::ObjectStore>,
    me: Query<'w, 's, &'static crate::net::ObjectStore, With<crate::net::SelfPlayer>>,
}

impl NampowerLive<'_, '_> {
    /// `GetItemStats` looks the record up with a callback, so a miss asks the server;
    /// `GetItemLevel` only reads.
    fn item(&self, q: &Item) -> Option<Record> {
        let ask = match self.commands.as_deref() {
            Some(commands) if q.ask => Ask::Event(commands),
            _ => Ask::Read,
        };
        let info = self.items.as_deref()?.template(q.entry, 0, ask)?;
        Some(item_record(info))
    }

    fn unit(&self, guid: u64) -> Option<UnitRecord> {
        if let Some(&entity) = self.index.as_deref().and_then(|index| index.0.get(&guid)) {
            let store = self.stores.get(entity).ok()?;
            if !store.is_unit() {
                return None;
            }
            let mut words = vec![0; UNIT_WORDS];
            for (at, value) in store.0.raw_fields() {
                match words.get_mut(usize::from(at)) {
                    Some(word) => *word = value,
                    None => break,
                }
            }
            return Some(UnitRecord::InView(Record {
                words,
                strings: Vec::new(),
            }));
        }
        let group = self.group.as_deref()?.as_of_now();
        if let Some(record) = group.member_record(guid) {
            return Some(UnitRecord::Member(member_record(guid, record)));
        }
        let (_, record) = group.pet_record(guid)?;
        Some(UnitRecord::MemberPet(member_pet_record(guid, record)))
    }

    fn modifier(&self, q: &Modifier) -> Option<(i32, i32)> {
        let spell = self.spells.as_deref()?.catalog.get(q.spell)?;
        self.mods.as_deref()?.flat_and_percent(spell, q.op)
    }

    /// `0x6ea000`: the row's base plus its per-level term over the spell's base level, at most its
    /// maximum, then the duration modifier.
    fn duration(&self, q: &Duration) -> Option<i32> {
        let spells = self.spells.as_deref()?;
        let spell = spells.catalog.get(q.spell)?;
        let Some(row) = spells.durations.get(spell.duration_index) else {
            return Some(0);
        };
        let skills = crate::spell::PlayerSkills {
            lines: self.skill_lines.as_deref().map(|lines| &lines.catalog),
            spells: Some(&spells.catalog),
            items: self.items.as_deref(),
        };
        let me = self.me.single().ok();
        let level = crate::spell::SpellLevel::Player { me, skills }.read(spell);
        let ms = (level as i32)
            .wrapping_sub(spell.base_level as i32)
            .wrapping_mul(row.per_level_ms)
            .wrapping_add(row.base_ms)
            .min(row.max_ms);
        Some(match self.mods.as_deref() {
            Some(mods) if !q.unmodified => mods.apply(spell, 1, ms),
            _ => ms,
        })
    }

    fn spell_power(&self) -> Option<([i32; 7], [i32; 7])> {
        let me = &self.me.single().ok()?.0;
        Some((
            std::array::from_fn(|s| me.player_mod_damage_done_pos(s as u8).unwrap_or(0)),
            std::array::from_fn(|s| me.player_mod_damage_done_neg(s as u8).unwrap_or(0)),
        ))
    }
}

impl crate::script_calls::live::LiveFamily for NampowerLive<'_, '_> {
    fn answer(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
        ask.answer(|q: &Item| self.item(q))
            || ask.answer(|q: &Unit| Some(self.unit(q.0)))
            || ask.answer(|q: &Modifier| self.modifier(q))
            || ask.answer(|q: &Duration| self.duration(q))
            || ask.answer(|_: &SpellPower| self.spell_power())
    }
}

/// `info` laid out as the reference's item record.
fn item_record(info: &ItemInfo) -> Record {
    let mut words = vec![0u32; ITEM_WORDS];
    let mut put = |at: usize, values: &[u32]| words[at..at + values.len()].copy_from_slice(values);
    put(0, &[info.class, info.subclass]);
    put(
        6,
        &[
            info.display_info_id,
            info.quality,
            info.flags,
            info.buy_price,
            info.sell_price,
            info.inventory_type,
            info.allowable_class as u32,
            info.allowable_race as u32,
            info.item_level,
            info.required_level,
            info.required_skill,
            info.required_skill_rank,
            info.required_spell,
            info.required_honor_rank,
            info.required_city_rank,
            info.required_rep_faction,
            info.required_rep_rank,
            info.max_count,
            info.stackable,
            info.container_slots,
        ],
    );
    for (i, &(stat, amount)) in info.stats.iter().take(10).enumerate() {
        put(26 + i, &[stat]);
        put(36 + i, &[amount as u32]);
    }
    for (i, damage) in info.damages.iter().take(5).enumerate() {
        put(46 + i, &[damage.min.to_bits()]);
        put(51 + i, &[damage.max.to_bits()]);
        put(56 + i, &[damage.school]);
    }
    put(61, &[info.armor]);
    put(62, &info.resistances.map(|r| r as u32));
    put(
        68,
        &[
            info.delay_ms,
            info.ammo_type,
            info.ranged_mod_range.to_bits(),
        ],
    );
    // An empty block's cooldowns are -1 on the wire.
    put(86, &[u32::MAX; 5]);
    put(96, &[u32::MAX; 5]);
    put(81, &[info.spell_charges_0 as u32]);
    for spell in info.spells.iter().filter(|spell| spell.index < 5) {
        let i = usize::from(spell.index);
        put(71 + i, &[spell.spell_id]);
        put(76 + i, &[spell.trigger]);
        put(81 + i, &[spell.charges as u32]);
        put(86 + i, &[spell.cooldown_ms as u32]);
        put(91 + i, &[spell.category]);
        put(96 + i, &[spell.category_cooldown_ms as u32]);
    }
    put(101, &[info.bonding]);
    put(
        103,
        &[
            info.page_text,
            info.language_id,
            info.page_material,
            info.start_quest,
            info.lock_id,
            info.material,
            info.sheath,
            info.random_property,
            info.block,
            info.item_set,
            info.max_durability,
            info.area,
            info.map,
            info.bag_family,
        ],
    );
    Record {
        words,
        strings: vec![
            ("displayName", info.name.clone()),
            ("description", info.description.clone()),
        ],
    }
}

/// The 48 aura slots of a group record's two blocks.
fn auras(blocks: [&Option<Vec<(u8, u16)>>; 2]) -> [u32; 48] {
    let mut slots = [0; 48];
    for &(slot, spell) in blocks.into_iter().flatten().flatten() {
        if let Some(cell) = slots.get_mut(usize::from(slot)) {
            *cell = u32::from(spell);
        }
    }
    slots
}

fn short(value: Option<u16>) -> u32 {
    value.map_or(0, u32::from)
}

fn member_record(guid: u64, r: &PartyMemberStatsInfo) -> Record {
    let (x, y) = r.position.unwrap_or_default();
    let mut words = vec![
        guid as u32,
        (guid >> 32) as u32,
        r.status.map_or(0, u32::from),
        r.power_type.map_or(0, u32::from),
        short(r.cur_hp),
        short(r.max_hp),
        short(r.cur_power),
        short(r.max_power),
        short(r.level),
        short(r.zone),
        i32::from(x) as u32,
        i32::from(y) as u32,
    ];
    words.extend(auras([&r.auras, &r.auras_negative]));
    Record {
        words,
        strings: Vec::new(),
    }
}

fn member_pet_record(guid: u64, r: &PartyMemberStatsInfo) -> Record {
    let mut words = vec![
        guid as u32,
        (guid >> 32) as u32,
        r.pet_power_type.map_or(0, u32::from),
        short(r.pet_model_id),
        short(r.pet_cur_hp),
        short(r.pet_max_hp),
        short(r.pet_cur_power),
        short(r.pet_max_power),
    ];
    words.extend(auras([&r.pet_auras, &r.pet_auras_negative]));
    Record {
        words,
        strings: vec![("name", r.pet_name.clone().unwrap_or_default())],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use benilla_protocol::messages::{ItemDamage, ItemSpellEntry};

    /// The dwords the exe reads: the item level at `+0x38`, block 0's charges at `+0x144`, the bag
    /// family at `+0x1d0`.
    #[test]
    fn an_item_lies_as_in_the_references_record() {
        let info = ItemInfo {
            item_level: 60,
            stats: vec![(7, -3)],
            damages: vec![ItemDamage {
                min: 1.5,
                max: 2.5,
                school: 2,
            }],
            spell_charges_0: 9,
            spells: vec![ItemSpellEntry {
                index: 2,
                spell_id: 133,
                trigger: 1,
                charges: -1,
                cooldown_ms: 1000,
                category: 4,
                category_cooldown_ms: 2000,
            }],
            resistances: [1, 2, 3, 4, 5, 6],
            armor: 100,
            bag_family: 9,
            description: "text".into(),
            ..crate::items::test_template("Blade")
        };
        let record = item_record(&info);
        let words = &record.words;
        assert_eq!(words[0x38 / 4], 60);
        assert_eq!(words[0x144 / 4], 9);
        assert_eq!(words[0x1d0 / 4], 9);
        assert_eq!((words[26], words[36] as i32), (7, -3));
        assert_eq!(
            (words[46], words[51], words[56]),
            (1.5f32.to_bits(), 2.5f32.to_bits(), 2)
        );
        assert_eq!(words[61..68], [100, 1, 2, 3, 4, 5, 6]);
        assert_eq!((words[73], words[83] as i32, words[88]), (133, -1, 1000));
        assert_eq!(words[86] as i32, -1, "an empty block's cooldown");
        assert_eq!(record.strings[0].1, "Blade");
        assert_eq!(record.strings[1].1, "text");
    }

    #[test]
    fn a_members_auras_keep_their_slots_and_its_position_its_sign() {
        let record = member_record(
            0x1_0000_0002,
            &PartyMemberStatsInfo {
                cur_hp: Some(50),
                position: Some((-10, 20)),
                auras: Some(vec![(3, 1126)]),
                auras_negative: Some(vec![(32, 589)]),
                ..Default::default()
            },
        );
        assert_eq!(record.words[..2], [2, 1]);
        assert_eq!((record.words[4], record.words[10] as i32), (50, -10));
        assert_eq!((record.words[12 + 3], record.words[12 + 32]), (1126, 589));
        assert_eq!(record.words.len(), 60);
    }
}
