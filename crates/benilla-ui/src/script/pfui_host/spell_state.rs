//! The live facts ClassicAPI's spell getters read beside `Spell.dbc`: the cast slots, the
//! auto-repeat spell, the book's tabs and their skill lines, the player's skill ranks, a spell's
//! engine range and modified radius, the reactive gates, the derived healing bonus, and the
//! control-loss exemption scans. Each is asked of the lent host at the call; with no host the
//! getters read the VM's copies, or nothing.
//!
//! Follows ClassicAPI's `spell/IsCurrent.cpp`, `spell/SlotTests.cpp`, `spell/Tabs.cpp`,
//! `spell/SkillLine.cpp`, `spell/HasRange.cpp`, `spell/Radius.cpp`, `spell/Reactive.cpp`,
//! `spell/BonusDamage.cpp`, `lossofcontrol/Info.cpp`.

use mlua::Lua;

use crate::script::live::{ask, LiveQuery};
use crate::script::{Model, SkillWords, SpellTabView};

/// The three spells `IsCurrentSpell` compares: the in-flight slot (`0xceca88`), the strike a cast
/// pushed aside (`0xcecaa8`) and the player's `UNIT_CHANNEL_SPELL`; 0 for an empty one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CurrentSpellsQuery;

impl LiveQuery for CurrentSpellsQuery {
    type Answer = [u32; 3];
}

/// Each book tab's `SkillLine.dbc` id in tab order, 0 for General (`0xb6f9c0`'s entries).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BookTabLinesQuery;

impl LiveQuery for BookTabLinesQuery {
    type Answer = Vec<u32>;
}

/// Spell `.0`'s reach for the active player: whether `GetMinMaxRange` (`0x6e3480`, no target)
/// gives a bound past 2^-22, and the largest base radius with the player's radius modifiers
/// (`SPELLMOD_RADIUS`) applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpellReachQuery(pub u32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpellReach {
    pub has_range: bool,
    pub radius: Option<f32>,
}

impl LiveQuery for SpellReachQuery {
    type Answer = Option<SpellReach>;
}

/// `C_Spell.IsSpellReactiveReady`'s three gates of the usable walk for spell `.0`: the combo
/// points, the caster's aura state and the target's. The answer is the verdict and, for a spell
/// that needs points the player holds, the unit holding them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReactiveQuery(pub u32);

impl LiveQuery for ReactiveQuery {
    type Answer = (bool, Option<u64>);
}

/// `GetSpellBonusHealing`'s derived sum: the worn items' flat healing, the earned set bonuses, the
/// player's buffs and passive known spells, each through its healing auras.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BonusHealingQuery;

impl LiveQuery for BonusHealingQuery {
    type Answer = i64;
}

/// One arm of the caster validator a control-loss effect falls under, by its exemption scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlArm {
    Stun,
    Fear,
    Confuse,
    Charm,
    Silence,
    Pacify,
}

impl ControlArm {
    /// The aura types the arm's scan asks about (`0x6e9ca0`'s callers).
    pub fn aura_types(self) -> &'static [u32] {
        match self {
            ControlArm::Stun => &[12],
            ControlArm::Fear => &[7],
            ControlArm::Confuse => &[5],
            ControlArm::Charm => &[6, 177, 2],
            ControlArm::Silence => &[27],
            ControlArm::Pacify => &[25],
        }
    }
}

/// Whether the arm's scan lets spell `spell` through for the active player: an aura of the arm's
/// types is on the player and the spell's immunities cover each such aura.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControlExemptQuery {
    pub spell: u32,
    pub arm: ControlArm,
}

impl LiveQuery for ControlExemptQuery {
    type Answer = bool;
}

/// [`CurrentSpellsQuery`] at the call; with no host the in-flight slot as last pushed alone.
pub fn current_spells(lua: &Lua) -> [u32; 3] {
    ask(lua, &CurrentSpellsQuery).unwrap_or_else(|| {
        let view = crate::script::action::cast_view(lua);
        [view.slot.unwrap_or(0), 0, 0]
    })
}

/// The auto-repeat spell (`0xceac30`) at the call.
pub fn auto_repeat(lua: &Lua) -> Option<u32> {
    crate::script::action::cast_view(lua).auto_repeat
}

/// `StopAutoRepeatSpell 0x6ea080` for a repeat that runs: `SpellStopCasting`'s host half, which stops
/// the repeat and leaves a cast alone (`0x6e6e80`).
pub fn stop_auto_repeat(lua: &Lua) -> mlua::Result<()> {
    crate::script::calls::submit(lua, crate::script::ScriptCall::SpellStopCasting)
}

/// The spell cells and the attack as they stand, for Nampower's `GetCurrentCastingInfo`.
pub fn cast_cells(lua: &Lua) -> crate::script::action::CastView {
    crate::script::action::cast_view(lua)
}

/// `CMSG_LEARN_TALENT` for a talent's rank, 0 for the first (Nampower's `LearnTalentRank`).
pub fn learn_talent(lua: &Lua, talent_id: u32, rank: u32) -> mlua::Result<()> {
    let learn = crate::script::TalentCall::Learn { talent_id, rank };
    crate::script::calls::submit(lua, crate::script::ScriptCall::Talent(learn))
}

/// The player's book tabs as they stand.
pub fn book_tabs(lua: &Lua) -> Vec<SpellTabView> {
    super::player_book(lua).tabs
}

/// Each tab's skill line, [`BookTabLinesQuery`]; empty with no host, which reads every tab as
/// lineless.
pub fn tab_lines(lua: &Lua) -> Vec<u32> {
    ask(lua, &BookTabLinesQuery).unwrap_or_default()
}

/// The player's rank, maximum and bonus in skill line `line` (`PlayerRank`), `None` for a line
/// no slot holds. The bonus is the slot's `+0x6` word, the permanent one. With no host, the
/// list's copy.
pub fn skill_rank(lua: &Lua, line: u32) -> Option<(u32, u32, i32)> {
    if let Some(words) = ask(lua, &SkillWords(line)) {
        return words.map(|w| (w.value, w.max, w.perm_bonus));
    }
    let model = lua.app_data_ref::<Model>()?;
    model
        .skills_live
        .entries
        .iter()
        .find(|e| e.skill_id == line)
        .map(|e| (e.value, e.max, e.perm_bonus))
}

/// [`SpellReachQuery`] at the call; `None` with no host or no such spell.
pub fn spell_reach(lua: &Lua, spell: u32) -> Option<SpellReach> {
    ask(lua, &SpellReachQuery(spell)).flatten()
}

/// [`ReactiveQuery`] at the call, the combo holder as `UnitGUID` writes it; not ready with no
/// host.
pub fn reactive(lua: &Lua, spell: u32) -> (bool, Option<String>) {
    let (ready, holder) = ask(lua, &ReactiveQuery(spell)).unwrap_or((false, None));
    (
        ready,
        holder
            .filter(|guid| *guid != 0)
            .map(super::guid_events::guid_string),
    )
}

/// `RecipeRowSpellID` over the craft window: the spell of the recipe at the 1-based `index`,
/// `None` with the window closed, on no recipe or past the rows.
pub fn craft_spell(lua: &Lua, index: usize) -> Option<u32> {
    let model = lua.app_data_ref::<Model>()?;
    crate::script::craft::recipe(&model, index).map(|r| r.spell_id)
}

/// [`BonusHealingQuery`] at the call; 0 with no host.
pub fn bonus_healing(lua: &Lua) -> i64 {
    ask(lua, &BonusHealingQuery).unwrap_or(0)
}

/// [`ControlExemptQuery`] at the call; with no host no spell is exempt.
pub fn control_exempt(lua: &Lua, spell: u32, arm: ControlArm) -> bool {
    ask(lua, &ControlExemptQuery { spell, arm }).unwrap_or(false)
}

/// The player's talent at the 1-based tab and index, as `GetTalentInfo` reads it at the call.
pub fn talent_at(lua: &Lua, tab: usize, index: usize) -> Option<crate::script::talent::TalentView> {
    let model = lua.app_data_ref::<Model>()?;
    crate::script::talent::talent_at(lua, &model, tab, index)
}

/// `GameTooltip:SetTalentByID(talentID)` (`talent/Tooltip.cpp`): a talent of the player's tree
/// through the engine's `SetTalent` with its tab and index, never one an addon put on the
/// tooltip; any other through the tooltip of its rank-1 spell (`rank_one`), rank shown; nothing
/// for an id neither finds. A non-table self or a non-number id raises the usage.
pub fn install_set_talent_by_id(
    lua: &Lua,
    rank_one: impl Fn(u32) -> Option<u32> + 'static,
) -> mlua::Result<()> {
    use mlua::{Table, Value};
    let methods: Table = lua.named_registry_value(crate::script::tooltip::REG_TOOLTIP_METHODS)?;
    let set_talent: mlua::Function = methods.get("SetTalent")?;
    methods.set(
        "SetTalentByID",
        lua.create_function(move |lua, (this, id): (Value, Value)| {
            let usage = || mlua::Error::runtime("Usage: GameTooltip:SetTalentByID(talentID)");
            let Value::Table(this) = this else {
                return Err(usage());
            };
            let Some(id) = lua.coerce_number(id)? else {
                return Err(usage());
            };
            let id = crate::script::binding_abi::ftol(id);
            if id <= 0 {
                return Ok(());
            }
            let id = id as u32;
            let found = {
                let Some(model) = lua.app_data_ref::<Model>() else {
                    return Ok(());
                };
                let tabs = crate::script::talent::tabs(lua, &model);
                (1..=tabs.len()).find_map(|tab| {
                    crate::script::talent::tab_talents(lua, &model, tab)
                        .iter()
                        .position(|t| t.talent_id == id)
                        .map(|index| (tab, index + 1))
                })
            };
            if let Some((tab, index)) = found {
                return set_talent.call::<()>((this, tab, index));
            }
            match rank_one(id) {
                Some(spell) => {
                    crate::script::tooltip_spell::pfui::show_by_id(lua, &this, spell.into())
                }
                None => Ok(()),
            }
        })?,
    )
}

/// An item's temporary enchant (`ITEM_FIELD_ENCHANTMENT` slot 1), as ClassicAPI's
/// `ReadTempEnchant` reads it (`item/WeaponEnchant.cpp`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TempEnchant {
    pub id: u32,
    pub charges: u32,
    /// The slot's duration field is nonzero.
    pub expires: bool,
    /// Ms left on its deadline cell, 0 when none or elapsed.
    pub remaining_ms: u64,
}

/// The temporary enchant on the item object of guid `.0`; `None` for no item or no enchant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TempEnchantQuery(pub u64);

impl crate::script::live::LiveQuery for TempEnchantQuery {
    type Answer = Option<TempEnchant>;
}

/// ClassicAPI's `IsConsumable` (`item/Consumable.cpp`) on item `.0`'s record peeked: ammo, a
/// thrown weapon, or an on-use spell that spends charges or takes reagents; `None` while the
/// record is not cached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemConsumableQuery(pub u32);

impl crate::script::live::LiveQuery for ItemConsumableQuery {
    type Answer = Option<bool>;
}

/// ClassicAPI's `GetItemStats` / `GetItemStatDelta` sum (`item/Stats.cpp`): item `.0` (entry and
/// random suffix) minus item `.1` when given, each record peeked: the nonzero keys with their
/// values and the DPS difference; `None` while either record is not cached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemStatsQuery(pub (u32, i32), pub Option<(u32, i32)>);

impl crate::script::live::LiveQuery for ItemStatsQuery {
    type Answer = Option<(Vec<(&'static str, i64)>, f64)>;
}

/// One field of [`ItemDataQuery`]'s answer.
#[derive(Clone, Debug, PartialEq)]
pub enum ItemDataValue {
    Number(f64),
    Text(String),
    Flag(bool),
    /// An array, 1-based.
    List(Vec<f64>),
    /// A map of numbers to numbers.
    Map(Vec<(f64, f64)>),
    /// The spell blocks: `id, trigger, charges, cooldown, category, categoryCooldown`.
    Spells(Vec<[f64; 6]>),
}

/// ClassicAPI's `PushItemDataTable` (`item/GetData.cpp`): item `.0`'s record fields as the host
/// holds them, peeked; `None` while it is not cached. The names, the icon, the equip key, the bag
/// family and the use spell the interface adds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemDataQuery(pub u32);

impl crate::script::live::LiveQuery for ItemDataQuery {
    type Answer = Option<Vec<(&'static str, ItemDataValue)>>;
}

/// ClassicAPI's `GetAverageItemLevel` walk (`item/AverageLevel.cpp`): the player list's slots
/// 0-68 (worn, backpack, bank and the bags), each item as `(slot0, entry, contents)`, where
/// `contents` is a container's held entries; the bank is read with no banker open, as the
/// reference reads the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CarriedItemsQuery;

impl crate::script::live::LiveQuery for CarriedItemsQuery {
    type Answer = Vec<(u8, u32, Option<Vec<u32>>)>;
}

/// `GetTrainerServiceItemLink`'s product: the item the recipe that wire spell `0` teaches makes,
/// through the wire spell's first `LEARN_SPELL` or `LEARN_PET_SPELL` effect, when the recipe's
/// effect 0 is `CREATE_ITEM`; `None` on any miss.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrainerProductQuery(pub u32);

impl LiveQuery for TrainerProductQuery {
    type Answer = Option<u32>;
}
