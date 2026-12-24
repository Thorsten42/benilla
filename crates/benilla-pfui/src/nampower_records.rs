//! Nampower's record getters: a spell's, an item's and a unit's fields by name, a spell's
//! modifiers, duration, range row and icon, and the player's bonus damage.
//!
//! A record is the dwords the reference holds it in plus its strings, and a field table names the
//! dwords. The spell records come from the DBC files, read when a getter first asks; the item, the
//! unit and the player's numbers are the host's, read at the call ([`live`]).
//!
//! Follows Nampower's `dbc_fields.cpp`, `unit_fields.cpp`, `party_member_fields.cpp`,
//! `lua_refs.cpp`, `spell_scripts.cpp`, `item_scripts.cpp`, `unit_scripts.cpp`.
// Deviation: an item's `duration` is 0 and its `bagFamily` is the bag family. 1.12.1's item record
// has no duration and ends with the bag family (`0x5da096` reads it at `+0x1d0`); Nampower's struct
// puts a duration there, so its `duration` answers the family and its `bagFamily` reads past the
// record.
// Deviation: an item's `rangedModRange` is the float the record holds and a unit's
// `powerCostModifier` the integers; Nampower reads each as the other type.
// Deviation: an item's stats and damages fill their arrays from the front, zeros after: the item
// cache keeps no empty slot. Spells keep their slots.
// Deviation: `GetSpellModifiers` answers the percent as a difference from 100 whenever there is a
// modifier, as Nampower's documentation has it ("10 for +10%"). Its code leaves the 100 in when
// there is no flat part, so a talent's 10 % reads 110.
// Deviation: `GetSpellPower` adds the negative values, which the server sends below zero, and
// answers "negative" signed; Nampower subtracts them, so a penalty raises its net value.
// Deviation: `GetSpellSlotTypeIdForName` names the spell in the book's first slot too; Nampower
// answers ID 0 for it.
// Deviation: a party member's `posX` and `posY` are signed, as the server sends them; Nampower
// reads them unsigned.
// Deviation: `GetUnitData` and `GetUnitField` answer nil for the GUID of an object that is no
// unit; Nampower reads its fields as a unit's.

use benilla_ui::script::{live, pfui_host};
use mlua::{Lua, Table, Value};
use std::collections::HashMap;
use std::rc::Rc;

/// The questions the getters ask the host.
pub mod query {
    use super::Record;
    use benilla_ui::script::live::LiveQuery;

    /// An item's record in [`super::ITEM_WORDS`] dwords; none while the cache does not hold it.
    pub struct Item {
        pub entry: u32,
        /// Ask the server on a miss.
        pub ask: bool,
    }
    impl LiveQuery for Item {
        type Answer = Record;
    }

    /// What the client holds of a unit.
    pub enum UnitRecord {
        /// In view: its descriptor's first [`super::UNIT_WORDS`] dwords.
        InView(Record),
        /// A group member out of view, laid out as [`super::MEMBER`].
        Member(Record),
        /// A group member's pet out of view, laid out as [`super::MEMBER_PET`].
        MemberPet(Record),
    }

    /// The unit's record; answered `None` within for a unit the client does not hold.
    pub struct Unit(pub u64);
    impl LiveQuery for Unit {
        type Answer = Option<UnitRecord>;
    }

    /// `0x6e6b30` for a spell and an op: the flat sum and `max(0, 100 + percent)`, none when no
    /// modifier applies.
    pub struct Modifier {
        pub spell: u32,
        pub op: u8,
    }
    impl LiveQuery for Modifier {
        type Answer = (i32, i32);
    }

    /// `0x6ea000` for the active player, in ms.
    pub struct Duration {
        pub spell: u32,
        pub unmodified: bool,
    }
    impl LiveQuery for Duration {
        type Answer = i32;
    }

    /// `PLAYER_FIELD_MOD_DAMAGE_DONE_POS` and `_NEG`; none without a player.
    pub struct SpellPower;
    impl LiveQuery for SpellPower {
        type Answer = ([i32; 7], [i32; 7]);
    }
}
use query::UnitRecord;

/// A record: its dwords and its strings by field name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    pub words: Vec<u32>,
    pub strings: Vec<(&'static str, String)>,
}

/// The dwords of 1.12.1's item record (`0x1d4` bytes).
pub const ITEM_WORDS: usize = 117;
/// The dwords of a unit's descriptor.
pub const UNIT_WORDS: usize = 188;

#[derive(Clone, Copy)]
enum Kind {
    I32,
    U32,
    F32,
    U64,
    Guid,
    U8,
}
use Kind::{Guid, F32, I32, U32, U64, U8};

/// A field: its name, first dword, type, and an array's length (0 for one value).
#[derive(Clone, Copy)]
pub struct Field(&'static str, usize, Kind, usize);

const SPELL: &[Field] = &[
    Field("id", 0, U32, 0),
    Field("school", 1, U32, 0),
    Field("category", 2, U32, 0),
    Field("castUI", 3, U32, 0),
    Field("dispel", 4, U32, 0),
    Field("mechanic", 5, U32, 0),
    Field("attributes", 6, U32, 0),
    Field("attributesEx", 7, U32, 0),
    Field("attributesEx2", 8, U32, 0),
    Field("attributesEx3", 9, U32, 0),
    Field("attributesEx4", 10, U32, 0),
    Field("stances", 11, U32, 0),
    Field("stancesNot", 12, U32, 0),
    Field("targets", 13, U32, 0),
    Field("targetCreatureType", 14, U32, 0),
    Field("requiresSpellFocus", 15, U32, 0),
    Field("casterAuraState", 16, U32, 0),
    Field("targetAuraState", 17, U32, 0),
    Field("castingTimeIndex", 18, U32, 0),
    Field("recoveryTime", 19, U32, 0),
    Field("categoryRecoveryTime", 20, U32, 0),
    Field("interruptFlags", 21, U32, 0),
    Field("auraInterruptFlags", 22, U32, 0),
    Field("channelInterruptFlags", 23, U32, 0),
    Field("procFlags", 24, U32, 0),
    Field("procChance", 25, U32, 0),
    Field("procCharges", 26, U32, 0),
    Field("maxLevel", 27, U32, 0),
    Field("baseLevel", 28, U32, 0),
    Field("spellLevel", 29, U32, 0),
    Field("durationIndex", 30, U32, 0),
    Field("powerType", 31, U32, 0),
    Field("manaCost", 32, U32, 0),
    Field("manaCostPerlevel", 33, U32, 0),
    Field("manaPerSecond", 34, U32, 0),
    Field("manaPerSecondPerLevel", 35, U32, 0),
    Field("rangeIndex", 36, U32, 0),
    Field("speed", 37, F32, 0),
    Field("modalNextSpell", 38, U32, 0),
    Field("stackAmount", 39, U32, 0),
    Field("equippedItemClass", 58, I32, 0),
    Field("equippedItemSubClassMask", 59, I32, 0),
    Field("equippedItemInventoryTypeMask", 60, I32, 0),
    Field("spellVisual", 115, U32, 0),
    Field("spellVisual2", 116, U32, 0),
    Field("spellIconID", 117, U32, 0),
    Field("activeIconID", 118, U32, 0),
    Field("spellPriority", 119, U32, 0),
    Field("manaCostPercentage", 156, U32, 0),
    Field("startRecoveryCategory", 157, U32, 0),
    Field("startRecoveryTime", 158, U32, 0),
    Field("maxTargetLevel", 159, U32, 0),
    Field("spellFamilyName", 160, U32, 0),
    Field("spellFamilyFlags", 161, U64, 0),
    Field("maxAffectedTargets", 163, U32, 0),
    Field("dmgClass", 164, U32, 0),
    Field("preventionType", 165, U32, 0),
    Field("stanceBarOrder", 166, U32, 0),
    Field("minFactionId", 170, U32, 0),
    Field("minReputation", 171, U32, 0),
    Field("requiredAuraVision", 172, U32, 0),
    Field("totem", 40, U32, 2),
    Field("reagent", 42, I32, 8),
    Field("reagentCount", 50, U32, 8),
    Field("effect", 61, U32, 3),
    Field("effectDieSides", 64, I32, 3),
    Field("effectBaseDice", 67, U32, 3),
    Field("effectDicePerLevel", 70, F32, 3),
    Field("effectRealPointsPerLevel", 73, F32, 3),
    Field("effectBasePoints", 76, I32, 3),
    Field("effectMechanic", 79, U32, 3),
    Field("effectImplicitTargetA", 82, U32, 3),
    Field("effectImplicitTargetB", 85, U32, 3),
    Field("effectRadiusIndex", 88, U32, 3),
    Field("effectApplyAuraName", 91, U32, 3),
    Field("effectAmplitude", 94, U32, 3),
    Field("effectMultipleValue", 97, F32, 3),
    Field("effectChainTarget", 100, U32, 3),
    Field("effectItemType", 103, U32, 3),
    Field("effectMiscValue", 106, I32, 3),
    Field("effectTriggerSpell", 109, U32, 3),
    Field("effectPointsPerComboPoint", 112, F32, 3),
    Field("dmgMultiplier", 167, F32, 3),
];
const SPELL_COLUMNS: usize = 173;
/// The spell record's strings and the first of each one's eight locale columns.
const SPELL_STRINGS: [(&str, usize); 4] = [
    ("name", 120),
    ("rank", 129),
    ("description", 138),
    ("tooltip", 147),
];

const ITEM: &[Field] = &[
    Field("class", 0, I32, 0),
    Field("subclass", 1, I32, 0),
    Field("displayInfoID", 6, I32, 0),
    Field("quality", 7, I32, 0),
    Field("flags", 8, I32, 0),
    Field("buyPrice", 9, I32, 0),
    Field("sellPrice", 10, I32, 0),
    Field("inventoryType", 11, I32, 0),
    Field("allowableClass", 12, I32, 0),
    Field("allowableRace", 13, I32, 0),
    Field("itemLevel", 14, I32, 0),
    Field("requiredLevel", 15, I32, 0),
    Field("requiredSkill", 16, I32, 0),
    Field("requiredSkillRank", 17, I32, 0),
    Field("requiredSpell", 18, I32, 0),
    Field("requiredHonorRank", 19, I32, 0),
    Field("requiredCityRank", 20, I32, 0),
    Field("requiredRep", 21, I32, 0),
    Field("requiredRepRank", 22, I32, 0),
    Field("maxCount", 23, I32, 0),
    Field("stackable", 24, I32, 0),
    Field("containerSlots", 25, I32, 0),
    Field("delay", 68, I32, 0),
    Field("ammoType", 69, I32, 0),
    Field("rangedModRange", 70, F32, 0),
    Field("bonding", 101, I32, 0),
    Field("pageText", 103, I32, 0),
    Field("languageID", 104, I32, 0),
    Field("pageMaterial", 105, I32, 0),
    Field("startQuestID", 106, I32, 0),
    Field("lockID", 107, I32, 0),
    Field("material", 108, I32, 0),
    Field("sheatheType", 109, I32, 0),
    Field("randomProperty", 110, I32, 0),
    Field("block", 111, I32, 0),
    Field("itemSet", 112, I32, 0),
    Field("maxDurability", 113, I32, 0),
    Field("area", 114, I32, 0),
    Field("map", 115, I32, 0),
    // Past the record, so 0.
    Field("duration", ITEM_WORDS, I32, 0),
    Field("bagFamily", 116, I32, 0),
    Field("bonusStat", 26, I32, 10),
    Field("bonusAmount", 36, I32, 10),
    Field("minDamage", 46, F32, 5),
    Field("maxDamage", 51, F32, 5),
    Field("damageType", 56, I32, 5),
    Field("resistances", 61, I32, 7),
    Field("spellID", 71, U32, 5),
    Field("spellTrigger", 76, I32, 5),
    Field("spellCharges", 81, I32, 5),
    Field("spellCooldown", 86, I32, 5),
    Field("spellCategory", 91, I32, 5),
    Field("spellCategoryCooldown", 96, I32, 5),
];

const UNIT: &[Field] = &[
    Field("charm", 6, Guid, 0),
    Field("summon", 8, Guid, 0),
    Field("charmedBy", 10, Guid, 0),
    Field("summonedBy", 12, Guid, 0),
    Field("createdBy", 14, Guid, 0),
    Field("target", 16, Guid, 0),
    Field("persuaded", 18, Guid, 0),
    Field("channelObject", 20, Guid, 0),
    Field("health", 22, U32, 0),
    Field("power1", 23, U32, 0),
    Field("power2", 24, U32, 0),
    Field("power3", 25, U32, 0),
    Field("power4", 26, U32, 0),
    Field("power5", 27, U32, 0),
    Field("maxHealth", 28, U32, 0),
    Field("maxPower1", 29, U32, 0),
    Field("maxPower2", 30, U32, 0),
    Field("maxPower3", 31, U32, 0),
    Field("maxPower4", 32, U32, 0),
    Field("maxPower5", 33, U32, 0),
    Field("level", 34, U32, 0),
    Field("factionTemplate", 35, U32, 0),
    Field("bytes0", 36, U32, 0),
    Field("flags", 46, U32, 0),
    Field("auraState", 125, U32, 0),
    Field("baseAttackTime", 126, U32, 0),
    Field("offhandAttackTime", 127, U32, 0),
    Field("rangedAttackTime", 128, U32, 0),
    Field("boundingRadius", 129, F32, 0),
    Field("combatReach", 130, F32, 0),
    Field("displayId", 131, U32, 0),
    Field("nativeDisplayId", 132, U32, 0),
    Field("mountDisplayId", 133, U32, 0),
    Field("minDamage", 134, F32, 0),
    Field("maxDamage", 135, F32, 0),
    Field("minOffhandDamage", 136, F32, 0),
    Field("maxOffhandDamage", 137, F32, 0),
    Field("bytes1", 138, U32, 0),
    Field("petNumber", 139, U32, 0),
    Field("petNameTimestamp", 140, U32, 0),
    Field("petExperience", 141, U32, 0),
    Field("petNextLevelExp", 142, U32, 0),
    Field("dynamicFlags", 143, U32, 0),
    Field("channelSpell", 144, U32, 0),
    Field("modCastSpeed", 145, F32, 0),
    Field("createdBySpell", 146, U32, 0),
    Field("npcFlags", 147, U32, 0),
    Field("npcEmoteState", 148, U32, 0),
    Field("trainingPoints", 149, U32, 0),
    Field("stat0", 150, U32, 0),
    Field("stat1", 151, U32, 0),
    Field("stat2", 152, U32, 0),
    Field("stat3", 153, U32, 0),
    Field("stat4", 154, U32, 0),
    Field("baseMana", 162, U32, 0),
    Field("baseHealth", 163, U32, 0),
    Field("bytes2", 164, U32, 0),
    Field("attackPower", 165, U32, 0),
    Field("attackPowerMods", 166, U32, 0),
    Field("attackPowerMultiplier", 167, F32, 0),
    Field("rangedAttackPower", 168, U32, 0),
    Field("rangedAttackPowerMods", 169, U32, 0),
    Field("rangedAttackPowerMultiplier", 170, F32, 0),
    Field("minRangedDamage", 171, F32, 0),
    Field("maxRangedDamage", 172, F32, 0),
    Field("virtualItemDisplay", 37, U32, 3),
    Field("virtualItemInfo", 40, U32, 6),
    Field("aura", 47, U32, 48),
    Field("auraFlags", 95, U32, 6),
    Field("auraLevels", 101, U8, 48),
    Field("auraApplications", 113, U8, 48),
    Field("resistances", 155, U32, 7),
    Field("powerCostModifier", 173, I32, 7),
    Field("powerCostMultiplier", 180, F32, 7),
];

/// A group member's record, one dword per value.
pub const MEMBER: &[Field] = &[
    Field("guid", 0, Guid, 0),
    Field("status", 2, U32, 0),
    Field("powerType", 3, U32, 0),
    Field("health", 4, U32, 0),
    Field("maxHealth", 5, U32, 0),
    Field("power", 6, U32, 0),
    Field("maxPower", 7, U32, 0),
    Field("level", 8, U32, 0),
    Field("zoneId", 9, U32, 0),
    Field("posX", 10, I32, 0),
    Field("posY", 11, I32, 0),
    Field("aura", 12, U32, 48),
];

/// A group member's pet's record, its `name` among the strings.
pub const MEMBER_PET: &[Field] = &[
    Field("guid", 0, Guid, 0),
    Field("powerType", 2, U32, 0),
    Field("displayId", 3, U32, 0),
    Field("health", 4, U32, 0),
    Field("maxHealth", 5, U32, 0),
    Field("power", 6, U32, 0),
    Field("maxPower", 7, U32, 0),
    Field("aura", 8, U32, 48),
];

impl Record {
    /// The record's first string: an item's name.
    pub(crate) fn name(&self) -> &str {
        self.strings.first().map_or("", |(_, name)| name)
    }

    pub(crate) fn word(&self, at: usize) -> u32 {
        self.words.get(at).copied().unwrap_or(0)
    }

    /// Value `i` of `field`.
    fn value(&self, lua: &Lua, field: &Field, i: usize) -> mlua::Result<Value> {
        let &Field(_, at, kind, _) = field;
        let long = |at| u64::from(self.word(at)) | u64::from(self.word(at + 1)) << 32;
        Ok(match kind {
            I32 => Value::Integer(i64::from(self.word(at + i) as i32)),
            U32 => Value::Integer(i64::from(self.word(at + i))),
            F32 => Value::Number(f64::from(f32::from_bits(self.word(at + i)))),
            U8 => Value::Integer(i64::from(self.word(at + i / 4).to_le_bytes()[i % 4])),
            U64 => Value::Number(long(at) as f64),
            Guid => Value::String(lua.create_string(guid_text(long(at)))?),
        })
    }

    fn fill(&self, lua: &Lua, field: &Field, table: &Table) -> mlua::Result<()> {
        for i in 0..field.3 {
            table.raw_set(i + 1, self.value(lua, field, i)?)?;
        }
        Ok(())
    }

    /// Every field in one table, `what`'s own unless `copy`.
    fn table(&self, lua: &Lua, what: &str, fields: &[Field], copy: bool) -> mlua::Result<Table> {
        let table = result_table(lua, what, "", copy)?;
        for field in fields {
            if field.3 == 0 {
                table.raw_set(field.0, self.value(lua, field, 0)?)?;
            } else {
                let nested = result_table(lua, what, field.0, copy)?;
                self.fill(lua, field, &nested)?;
                table.raw_set(field.0, nested)?;
            }
        }
        for (name, text) in &self.strings {
            table.raw_set(*name, text.as_str())?;
        }
        Ok(table)
    }

    /// The field `name`; none when the record has no such field.
    fn field(
        &self,
        lua: &Lua,
        what: &str,
        fields: &[Field],
        name: &str,
        copy: bool,
    ) -> mlua::Result<Option<Value>> {
        if let Some(field) = fields.iter().find(|f| f.0 == name) {
            if field.3 == 0 {
                return self.value(lua, field, 0).map(Some);
            }
            let table = result_table(lua, what, name, copy)?;
            self.fill(lua, field, &table)?;
            return Ok(Some(Value::Table(table)));
        }
        match self.strings.iter().find(|(field, _)| *field == name) {
            Some((_, text)) => Ok(Some(Value::String(lua.create_string(text)?))),
            None => Ok(None),
        }
    }
}

pub(crate) fn guid_text(guid: u64) -> String {
    format!("0x{guid:016X}")
}

const TABLES: &str = "benilla.pfui.nampower_tables";

/// The table a getter answers with: a new one for `copy`, else the one `what` and `part` always
/// answer with, so a getter called every frame makes no garbage.
pub(crate) fn result_table(lua: &Lua, what: &str, part: &str, copy: bool) -> mlua::Result<Table> {
    if copy {
        return lua.create_table();
    }
    let tables: Table = lua.named_registry_value(TABLES)?;
    let key = format!("{what}/{part}");
    if let Some(table) = tables.raw_get::<Option<Table>>(key.as_str())? {
        return Ok(table);
    }
    let table = lua.create_table()?;
    tables.raw_set(key, &table)?;
    Ok(table)
}

/// A DBC file's rows and strings, found by the first column.
struct Dbc {
    columns: usize,
    rows: Vec<u32>,
    text: Vec<u8>,
    by_id: HashMap<u32, usize>,
}

impl Dbc {
    /// Reads `bytes`; none when they are no DBC of at least `columns` dword columns.
    fn read(bytes: &[u8], columns: usize) -> Option<Self> {
        let word = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
        let (count, stored, size) = (word(4)? as usize, word(8)? as usize, word(12)? as usize);
        if bytes.get(..4)? != b"WDBC" || stored < columns || size != stored * 4 {
            return None;
        }
        let end = 20 + count.checked_mul(size)?;
        let rows: Vec<u32> = bytes
            .get(20..end)?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|w| u32::from_le_bytes(*w))
            .collect();
        let by_id = (0..count).map(|row| (rows[row * stored], row)).collect();
        Some(Dbc {
            columns: stored,
            rows,
            text: bytes.get(end..)?.to_vec(),
            by_id,
        })
    }

    fn row(&self, id: u32) -> Option<&[u32]> {
        let at = self.by_id.get(&id)? * self.columns;
        self.rows.get(at..at + self.columns)
    }

    fn text(&self, at: u32) -> String {
        let bytes = self.text.get(at as usize..).unwrap_or_default();
        let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
        String::from_utf8_lossy(&bytes[..end]).into_owned()
    }
}

/// Reads a file of the install by its archive path.
pub type ReadFile = fn(&str) -> Option<Vec<u8>>;

/// The DBC files the getters read, each on its first use: the spell table alone takes some 15 MB,
/// which a player without such an addon never needs.
struct Files {
    read: ReadFile,
    locale: usize,
    spells: std::cell::OnceCell<Option<Dbc>>,
    icons: std::cell::OnceCell<Option<Dbc>>,
    ranges: std::cell::OnceCell<Option<Dbc>>,
    items: std::cell::OnceCell<Option<Dbc>>,
}

impl Files {
    fn load(&self, name: &str, columns: usize) -> Option<Dbc> {
        Dbc::read(&(self.read)(&format!("DBFilesClient/{name}.dbc"))?, columns)
    }

    fn spells(&self) -> Option<&Dbc> {
        self.spells
            .get_or_init(|| self.load("Spell", SPELL_COLUMNS))
            .as_ref()
    }

    fn spell(&self, id: u32) -> Option<Record> {
        let spells = self.spells()?;
        let row = spells.row(id)?;
        Some(Record {
            words: row.to_vec(),
            strings: SPELL_STRINGS
                .iter()
                .map(|&(name, at)| (name, spells.text(row[at + self.locale])))
                .collect(),
        })
    }

    fn knows_spell(&self, id: u32) -> bool {
        self.spells().is_some_and(|spells| spells.row(id).is_some())
    }

    /// `SpellIcon.dbc`'s path.
    fn spell_icon(&self, id: u32) -> Option<String> {
        let icons = self
            .icons
            .get_or_init(|| self.load("SpellIcon", 2))
            .as_ref()?;
        shown_icon(icons.text(icons.row(id)?[1]))
    }

    /// An item display's inventory icon (`0x5d88b0`).
    fn item_icon(&self, display: u32) -> Option<String> {
        let items = self
            .items
            .get_or_init(|| self.load("ItemDisplayInfo", 6))
            .as_ref()?;
        let icon = items.text(items.row(display)?[5]);
        if icon.is_empty() {
            return None;
        }
        shown_icon(format!("Interface\\Icons\\{icon}"))
    }

    /// A `SpellRange.dbc` row: minimum, maximum, flags and name, English when the client's
    /// language has none.
    fn range(&self, id: u32) -> Option<(f64, f64, u32, String)> {
        let ranges = self
            .ranges
            .get_or_init(|| self.load("SpellRange", 12))
            .as_ref()?;
        let row = ranges.row(id)?;
        let name = Some(ranges.text(row[4 + self.locale]))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| ranges.text(row[4]));
        let yards = |at: usize| f64::from(f32::from_bits(row[at]));
        Some((yards(1), yards(2), row[3], name))
    }
}

/// An icon path unless it is empty or the question mark.
fn shown_icon(path: String) -> Option<String> {
    (!path.is_empty() && !path.contains("QuestionMark")).then_some(path)
}

/// `spell`'s record; none for a spell the client lacks.
pub(crate) fn spell_record(lua: &Lua, spell: u32) -> Option<Record> {
    files(lua)?.spell(spell)
}

/// An item display's inventory icon, the question mark for none.
pub(crate) fn item_icon_path(lua: &Lua, display: u32) -> String {
    files(lua)
        .and_then(|files| files.item_icon(display))
        .unwrap_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".into())
}

fn files(lua: &Lua) -> Option<Rc<Files>> {
    lua.app_data_ref::<Rc<Files>>().map(|files| files.clone())
}

/// Gives the getters the install's files, for the client's `locale`.
pub fn set_files(lua: &Lua, read: ReadFile, locale: &str) {
    lua.set_app_data(Rc::new(Files {
        read,
        locale: crate::creature::locale_slot(locale),
        spells: Default::default(),
        icons: Default::default(),
        ranges: Default::default(),
        items: Default::default(),
    }));
}

pub(crate) fn usage<T>(text: &str) -> mlua::Result<T> {
    Err(mlua::Error::runtime(text))
}

/// `lua_isnumber`, then the cast to an integer; a number no integer holds is none.
pub(crate) fn integer(lua: &Lua, value: &Value) -> mlua::Result<Option<i64>> {
    Ok(lua
        .coerce_number(value.clone())?
        .filter(|n| n.abs() <= 9_007_199_254_740_992.0)
        .map(|n| n as i64))
}

/// A record's ID; one no record has for a number out of range.
pub(crate) fn id(lua: &Lua, value: &Value, wrong: &str) -> mlua::Result<u32> {
    match integer(lua, value)? {
        Some(n) => Ok(u32::try_from(n).unwrap_or(u32::MAX)),
        None => usage(wrong),
    }
}

/// `GetUnitGuidFromString`: the token resolver, which raises for a name it does not know, then any
/// hexadecimal string.
///
/// Deviation: `"player"` names the entering character while the addons load, where Nampower asks
/// 1.12's resolver and gets nobody, because the layer has one resolver and ClassicAPI's, the one
/// it follows, answers from then on.
pub(crate) fn unit_guid(lua: &Lua, unit: &str) -> mlua::Result<Option<u64>> {
    if unit.is_empty() {
        return Ok(None);
    }
    let hex = unit.strip_prefix("0x").or_else(|| unit.strip_prefix("0X"));
    let guid = match hex {
        Some(hex) => {
            pfui_host::auras::unit_guid(lua, unit).or_else(|| u64::from_str_radix(hex, 16).ok())
        }
        None => pfui_host::units::guid(lua, unit)?,
    };
    Ok(guid.filter(|guid| *guid != 0))
}

pub(crate) fn copies(lua: &Lua, value: &Value) -> mlua::Result<bool> {
    Ok(integer(lua, value)?.is_some_and(|n| n != 0))
}

/// `lua_isstring`: a string or a number.
pub(crate) fn text(lua: &Lua, value: &Value, wrong: &str) -> mlua::Result<String> {
    match value {
        Value::String(_) | Value::Integer(_) | Value::Number(_) => Ok(lua
            .coerce_string(value.clone())?
            .map(|s| s.to_string_lossy())
            .unwrap_or_default()),
        _ => usage(wrong),
    }
}

const GET_UNIT_DATA: &str = "Usage: GetUnitData(unitToken, [copy]) - unitToken can be 'player', \
                             'target', 'pet', etc., or a GUID string";
const GET_UNIT_FIELD: &str = "Usage: GetUnitField(unitToken, fieldName, [copy]) - unitToken can \
                              be 'player', 'target', 'pet', etc., or a GUID string";
const GET_SPELL_MODIFIERS: &str = "Usage: GetSpellModifiers(spellId, modifierType) - \
    modifierType: 0=DAMAGE, 1=DURATION, 2=THREAT, 3=ATTACK_POWER, 4=CHARGES, 5=RANGE, 6=RADIUS, \
    7=CRITICAL_CHANCE, 8=ALL_EFFECTS, 9=NOT_LOSE_CASTING_TIME, 10=CASTING_TIME, 11=COOLDOWN, \
    12=SPEED, 14=COST, 15=CRIT_DAMAGE_BONUS, 16=RESIST_MISS_CHANCE, 17=JUMP_TARGETS, \
    18=CHANCE_OF_SUCCESS, 19=ACTIVATION_TIME, 20=EFFECT_PAST_FIRST, 21=CASTING_TIME_OLD, 22=DOT, \
    23=HASTE, 24=SPELL_BONUS_DAMAGE, 27=MULTIPLE_VALUE, 28=RESIST_DISPEL_CHANCE";
const UNKNOWN_FIELD: &str = "Unknown field name";

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_named_registry_value(TABLES, lua.create_table()?)?;
    install_spells(lua)?;
    install_items(lua)?;
    install_units(lua)
}

fn install_spells(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    globals.set(
        "GetSpellRec",
        lua.create_function(|lua, (spell, copy): (Value, Value)| {
            let spell = id(lua, &spell, "Usage: GetSpellRec(spellId, [copy])")?;
            let copy = copies(lua, &copy)?;
            files(lua)
                .and_then(|files| files.spell(spell))
                .map(|record| record.table(lua, "spell", SPELL, copy))
                .transpose()
        })?,
    )?;
    globals.set(
        "GetSpellRecField",
        lua.create_function(|lua, (spell, name, copy): (Value, Value, Value)| {
            const USAGE: &str = "Usage: GetSpellRecField(spellId, fieldName, [copy])";
            let spell = id(lua, &spell, USAGE)?;
            let name = text(lua, &name, USAGE)?;
            let copy = copies(lua, &copy)?;
            let Some(record) = files(lua).and_then(|files| files.spell(spell)) else {
                return Ok(Value::Nil);
            };
            match record.field(lua, "spellField", SPELL, &name, copy)? {
                Some(value) => Ok(value),
                None => usage(UNKNOWN_FIELD),
            }
        })?,
    )?;
    globals.set(
        "GetSpellIconTexture",
        lua.create_function(|lua, icon: Value| {
            let icon = id(lua, &icon, "Usage: GetSpellIconTexture(spellIconId)")?;
            Ok(files(lua).and_then(|files| files.spell_icon(icon)))
        })?,
    )?;
    globals.set(
        "GetSpellIdForName",
        lua.create_function(|lua, name: Value| {
            let name = text(lua, &name, "Usage: GetSpellIdForName(spellName)")?;
            Ok(pfui_host::spell_named(lua, &name).map_or(0, |spell| spell.spell_id))
        })?,
    )?;
    globals.set(
        "GetSpellNameAndRankForId",
        lua.create_function(|lua, spell: Value| {
            let spell = id(lua, &spell, "Usage: GetSpellNameAndRankForId(spellId)")?;
            let Some(record) = files(lua).and_then(|files| files.spell(spell)) else {
                return usage("Spell not found");
            };
            let mut strings = record.strings.into_iter().map(|(_, text)| text);
            Ok((strings.next(), strings.next()))
        })?,
    )?;
    globals.set(
        "GetSpellSlotTypeIdForName",
        lua.create_function(|lua, name: Value| {
            let name = text(lua, &name, "Usage: GetSpellSlotTypeIdForName(spellName)")?;
            Ok(match pfui_host::spell_named(lua, &name) {
                Some(spell) => (
                    spell.slot,
                    if spell.pet { "pet" } else { "spell" },
                    spell.spell_id,
                ),
                None => (0, "unknown", 0),
            })
        })?,
    )?;
    globals.set(
        "GetSpellModifiers",
        lua.create_function(|lua, (spell, op): (Value, Value)| {
            let (Some(_), Some(op)) = (integer(lua, &spell)?, integer(lua, &op)?) else {
                return usage(GET_SPELL_MODIFIERS);
            };
            let Some(op) = u8::try_from(op).ok().filter(|op| *op <= 28) else {
                return usage("Invalid modifier type. Must be between 0 and 28.");
            };
            let spell = id(lua, &spell, GET_SPELL_MODIFIERS)?;
            if !files(lua).is_some_and(|files| files.knows_spell(spell)) {
                return usage("Invalid spell id");
            }
            Ok(match live::ask(lua, &query::Modifier { spell, op }) {
                Some((flat, percent)) => (flat, percent - 100, 1),
                None => (0, 0, 0),
            })
        })?,
    )?;
    globals.set(
        "GetSpellPower",
        lua.create_function(|lua, mode: Value| {
            let Some((positive, negative)) = live::ask(lua, &query::SpellPower) else {
                return Ok(mlua::MultiValue::from_iter([Value::Nil]));
            };
            let mode = text(lua, &mode, "").unwrap_or_default();
            let of = |school: usize| {
                if mode.eq_ignore_ascii_case("positive") {
                    positive[school]
                } else if mode.eq_ignore_ascii_case("negative") {
                    negative[school]
                } else {
                    positive[school].wrapping_add(negative[school])
                }
            };
            Ok((0..7)
                .map(|school| Value::Integer(i64::from(of(school))))
                .collect())
        })?,
    )?;
    globals.set(
        "GetSpellDuration",
        lua.create_function(|lua, (spell, ignore): (Value, Value)| {
            let spell = id(
                lua,
                &spell,
                "Usage: GetSpellDuration(spellId [, ignoreModifiers])",
            )?;
            // Compared as it is, not cast first: 0.5 ignores them too.
            let unmodified = lua.coerce_number(ignore)?.is_some_and(|n| n != 0.0);
            if !files(lua).is_some_and(|files| files.knows_spell(spell)) {
                return Ok(None);
            }
            let ms = live::ask(lua, &query::Duration { spell, unmodified });
            Ok(Some(ms.unwrap_or(0).max(0)))
        })?,
    )?;
    globals.set(
        "GetSpellRangeData",
        lua.create_function(|lua, range: Value| {
            let range = id(lua, &range, "Usage: GetSpellRangeData(rangeIndex)")?;
            let Some((min, max, flags, name)) = files(lua).and_then(|files| files.range(range))
            else {
                return Ok(mlua::MultiValue::from_iter([Value::Nil]));
            };
            Ok(mlua::MultiValue::from_iter([
                Value::Number(min),
                Value::Number(max),
                Value::Integer(i64::from(flags)),
                Value::String(lua.create_string(name)?),
            ]))
        })?,
    )
}

fn install_items(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    globals.set(
        "GetItemIconTexture",
        lua.create_function(|lua, display: Value| {
            let display = id(lua, &display, "Usage: GetItemIconTexture(displayInfoId)")?;
            Ok(files(lua).and_then(|files| files.item_icon(display)))
        })?,
    )?;
    globals.set(
        "GetItemLevel",
        lua.create_function(|lua, item: Value| {
            let entry = id(lua, &item, "Usage: GetItemLevel(itemId)")?;
            match live::ask(lua, &query::Item { entry, ask: false }) {
                Some(record) => Ok(record.word(14)),
                None => usage("Item not found in DBCache"),
            }
        })?,
    )?;
    globals.set(
        "GetItemStats",
        lua.create_function(|lua, (item, copy): (Value, Value)| {
            let entry = id(lua, &item, "Usage: GetItemStats(itemId, [copy])")?;
            let copy = copies(lua, &copy)?;
            live::ask(lua, &query::Item { entry, ask: true })
                .map(|record| record.table(lua, "item", ITEM, copy))
                .transpose()
        })?,
    )?;
    globals.set(
        "GetItemStatsField",
        lua.create_function(|lua, (item, name, copy): (Value, Value, Value)| {
            const USAGE: &str = "Usage: GetItemStatsField(itemId, fieldName, [copy])";
            let entry = id(lua, &item, USAGE)?;
            let name = text(lua, &name, USAGE)?;
            let copy = copies(lua, &copy)?;
            let Some(record) = live::ask(lua, &query::Item { entry, ask: true }) else {
                return Ok(Value::Nil);
            };
            match record.field(lua, "itemField", ITEM, &name, copy)? {
                Some(value) => Ok(value),
                None => usage(UNKNOWN_FIELD),
            }
        })?,
    )
}

fn install_units(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    globals.set(
        "GetUnitGUID",
        lua.create_function(|lua, unit: Value| {
            let unit = text(lua, &unit, "Usage: GetUnitGUID(unitToken)")?;
            Ok(unit_guid(lua, &unit)?.map(guid_text))
        })?,
    )?;
    globals.set(
        "GetUnitData",
        lua.create_function(|lua, (unit, copy): (Value, Value)| {
            let unit = text(lua, &unit, GET_UNIT_DATA)?;
            let copy = copies(lua, &copy)?;
            let held = unit_guid(lua, &unit)?.and_then(|guid| live::ask(lua, &query::Unit(guid)));
            match held.flatten() {
                Some(UnitRecord::InView(record)) => record.table(lua, "unit", UNIT, copy).map(Some),
                _ => Ok(None),
            }
        })?,
    )?;
    // The host's own reader answers from the frame's snapshot where no host is lent.
    let snapshot: mlua::Function = globals.get("GetUnitField")?;
    lua.set_named_registry_value("benilla.pfui.unit_field_snapshot", snapshot)?;
    globals.set(
        "GetUnitField",
        lua.create_function(|lua, (unit, name, copy): (Value, Value, Value)| {
            let unit = text(lua, &unit, GET_UNIT_FIELD)?;
            let name = text(lua, &name, GET_UNIT_FIELD)?;
            let copy = copies(lua, &copy)?;
            let Some(guid) = unit_guid(lua, &unit)? else {
                return Ok(Value::Nil);
            };
            let Some(held) = live::ask(lua, &query::Unit(guid)) else {
                return lua
                    .named_registry_value::<mlua::Function>("benilla.pfui.unit_field_snapshot")?
                    .call((unit, name));
            };
            let (record, what, fields) = match held {
                Some(UnitRecord::InView(record)) => (record, "unitField", UNIT),
                Some(UnitRecord::Member(record)) => (record, "memberField", MEMBER),
                Some(UnitRecord::MemberPet(record)) => (record, "memberPetField", MEMBER_PET),
                None => return Ok(Value::Nil),
            };
            match record.field(lua, what, fields, &name, copy)? {
                Some(value) => Ok(value),
                // An unknown field of a member's record is nil.
                None if what != "unitField" => Ok(Value::Nil),
                None => usage(UNKNOWN_FIELD),
            }
        })?,
    )
}

#[cfg(test)]
#[path = "nampower_records_tests.rs"]
mod tests;
