//! Profession links (`|Htrade:…|h`), the engine half of the ClassicAPI addon's TradeSkillLink.lua:
//! `GetTradeSkillListLink` and `GetCraftListLink` build the player's link for the open window as
//! ClassicAPI builds it, from 3.3.5's encoder, so a ClassicAPI client opens it:
//!
//! `|cffffd000|Htrade:<spellID>:<rank>:<maxRank>:<GUID>:<bits>|h[<spell name>]|h|r`
//!
//! `spellID` is the profession spell that opens the window (its first effect the trade skill),
//! `rank` and `maxRank` the window's, `GUID` the player's in upper-case hex, and `bits` one bit per
//! `SkillLineAbility.dbc` row of the skill line in row order, six to a base64 character, low bit
//! first: set when the player knows the row's spell and the row's race and class masks take the
//! player (3.3.5's encoder ignores the rows' exclusion flags).
//!
//! A link clicked in chat (`SetHyperlink("trade:…")`) is read back the same way and opens the
//! opener's window on the linker's recipes and rank ([`Catalog::read_link`]), the opener's line
//! taken through its row for the linker's race and class from the name cache; a linker the cache
//! misses is asked for and the link opens on the answer ([`linker_arrived`]).
//! `IsTradeSkillLinked` and `IsCraftLinked` then answer true and the linker's name.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use benilla_ui::script::pfui_host;
use mlua::Lua;

use crate::creature::{number, rows, string};

/// `SPELL_EFFECT_TRADE_SKILL`, the first effect of a profession window's opener.
const TRADE_SKILL: f64 = 47.0;

/// 3.3.5's `s_base64Encode`.
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// One `SkillLineAbility.dbc` row of a line: its spell and its race and class masks.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Row {
    spell: u32,
    race_mask: u32,
    class_mask: u32,
}

impl Row {
    /// 3.3.5's `SpellTableMatchRaceClass` with no exclusions.
    fn admits(&self, race: u32, class: u32) -> bool {
        let takes =
            |mask: u32, id: u32| mask == 0 || (1..=32).contains(&id) && mask & (1 << (id - 1)) != 0;
        takes(self.race_mask, race) && takes(self.class_mask, class)
    }
}

/// An opener: its craft type (`EffectMiscValue[0]`, 0 for the TradeSkill window) and name.
#[derive(Clone, Debug, PartialEq)]
struct Opener {
    craft_type: u32,
    name: String,
}

/// The rows and ids the links are built from.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    /// Each line's rows in row-id order.
    lines: BTreeMap<u32, Vec<Row>>,
    /// Each spell's rows, as `(line, row)`.
    by_spell: HashMap<u32, Vec<(u32, Row)>>,
    /// Race and class file tokens, lower-cased, to their ids.
    races: HashMap<String, u32>,
    classes: HashMap<String, u32>,
    openers: BTreeMap<u32, Opener>,
}

impl Catalog {
    pub fn read(
        read: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let mut catalog = Self::default();
        let abilities = rows(read, "SkillLineAbility", 15)?;
        let mut ordered = Vec::new();
        for record in abilities.records() {
            ordered.push((
                number(record, 0)?,
                number(record, 1)?,
                Row {
                    spell: number(record, 2)?,
                    race_mask: number(record, 3)?,
                    class_mask: number(record, 4)?,
                },
            ));
        }
        ordered.sort_by_key(|(id, _, _)| *id);
        for (_, line, row) in ordered {
            catalog.lines.entry(line).or_default().push(row);
            catalog
                .by_spell
                .entry(row.spell)
                .or_default()
                .push((line, row));
        }
        let races = rows(read, "ChrRaces", 29)?;
        for record in races.records() {
            catalog.races.insert(
                string(&races, record, 15)?.to_lowercase(),
                number(record, 0)?,
            );
        }
        let classes = rows(read, "ChrClasses", 17)?;
        for record in classes.records() {
            catalog.classes.insert(
                string(&classes, record, 14)?.to_lowercase(),
                number(record, 0)?,
            );
        }
        Ok(catalog)
    }

    /// Install the link functions, the openers taken from the spell catalog.
    pub fn install(&self, lua: &Lua, spells: &crate::spell::Catalog) -> mlua::Result<()> {
        let mut catalog = self.clone();
        catalog.openers = spells
            .0
            .iter()
            .filter(|(_, spell)| {
                spell
                    .effects
                    .first()
                    .and_then(|effect| effect.get("effect"))
                    == Some(&TRADE_SKILL)
            })
            .map(|(id, spell)| {
                let craft_type = spell.effects[0]
                    .get("miscValue")
                    .map_or(0, |misc| misc.max(0.0) as u32);
                (
                    *id,
                    Opener {
                        craft_type,
                        name: spell.name.clone(),
                    },
                )
            })
            .collect();
        let catalog = Rc::new(catalog);
        let globals = lua.globals();
        let links = catalog.clone();
        globals.set(
            "GetTradeSkillListLink",
            lua.create_function(move |lua, ()| Ok(links.link(lua, false)))?,
        )?;
        let links = catalog.clone();
        globals.set(
            "GetCraftListLink",
            lua.create_function(move |lua, ()| Ok(links.link(lua, true)))?,
        )?;
        lua.set_app_data(LinkReader(catalog.clone()));
        let reader = catalog;
        benilla_ui::script::pfui_host::professions::set_link_reader(
            lua,
            lua.create_function(move |lua, link: String| reader.open(lua, link))?,
        )?;
        // 3.3.5's `isLinked, linkedName`: another player's book, and the name the name cache holds.
        for (name, craft) in [("IsTradeSkillLinked", false), ("IsCraftLinked", true)] {
            globals.set(
                name,
                lua.create_function(move |lua, ()| {
                    use benilla_ui::script::pfui_host::{professions, units};
                    let Some(guid) = professions::linked(lua, craft)
                        .filter(|guid| *guid != units::player_guid(lua))
                    else {
                        return Ok((false, None));
                    };
                    let name = lua
                        .globals()
                        .get::<mlua::Function>("GetPlayerInfoByGUID")
                        .and_then(|info| info.call::<mlua::MultiValue>(format!("0x{guid:016X}")))
                        .ok()
                        .and_then(|values| values.into_iter().nth(5))
                        .and_then(|name| match name {
                            mlua::Value::String(name) => Some(name.to_string_lossy()),
                            _ => None,
                        });
                    Ok((true, name))
                })?,
            )?;
        }
        Ok(())
    }

    /// A clicked link: opened on the linker's race and class from the name cache (ClassicAPI's
    /// `Link::Open` then `Window::ShowLinked`), or kept until the cache's answer when it misses.
    fn open(&self, lua: &Lua, link: String) -> mlua::Result<()> {
        let Some(parsed) = parse(&link) else {
            return Ok(());
        };
        match self.linker(lua, parsed.guid) {
            Some((race, class)) => self.show(lua, &parsed, race, class),
            None => {
                let guid = parsed.guid;
                pfui_host::session::with(lua, |pending: &mut PendingLinks| {
                    pending.0.entry(guid).or_default().push(link)
                });
                pfui_host::professions::ask_linker(lua, guid)
            }
        }
    }

    /// The linker's race and class ids: the host's name cache at the call; with no host, the
    /// tokens `GetPlayerInfoByGUID` reads.
    fn linker(&self, lua: &Lua, guid: u64) -> Option<(u32, u32)> {
        if let Some(answer) = pfui_host::professions::linker(lua, guid) {
            return answer;
        }
        let values: mlua::MultiValue = lua
            .globals()
            .get::<mlua::Function>("GetPlayerInfoByGUID")
            .and_then(|info| info.call(format!("0x{guid:016X}")))
            .ok()?;
        let token = |at: usize| match values.get(at) {
            Some(mlua::Value::String(token)) => Some(token.to_string_lossy().to_lowercase()),
            _ => None,
        };
        Some((*self.races.get(&token(3)?)?, *self.classes.get(&token(1)?)?))
    }

    /// `ShowLinked`'s request: the window opens on what the bits name.
    fn show(&self, lua: &Lua, parsed: &Parsed, race: u32, class: u32) -> mlua::Result<()> {
        let Some(read) = self.decode(parsed, race, class) else {
            return Ok(());
        };
        pfui_host::professions::request_link(
            lua,
            read.opener,
            read.guid,
            read.spells,
            read.rank,
            read.max_rank,
        )
    }

    /// A clicked link's opener, ranks, linker and the spells its set bits name, for a linker of
    /// `race` and `class`; `None` for no linker, an opener with no row for them, or bits whose
    /// length does not match the line's rows.
    #[cfg(test)]
    fn read_link(&self, link: &str, race: u32, class: u32) -> Option<Read> {
        self.decode(&parse(link)?, race, class)
    }

    /// The opener's line through its row for the linker's race and class (the engine's ability
    /// lookup), then the line's rows the bits set.
    fn decode(&self, parsed: &Parsed, race: u32, class: u32) -> Option<Read> {
        let (line, _) = self
            .by_spell
            .get(&parsed.opener)?
            .iter()
            .find(|(_, row)| row.admits(race, class))?;
        let rows = self.lines.get(line)?;
        let bits = parsed.bits.as_bytes();
        if bits.len() != rows.len().div_ceil(6) {
            return None;
        }
        let mut spells = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            let value = BASE64
                .iter()
                .position(|c| *c == bits[index / 6])
                .unwrap_or(0);
            if value & 1 << (index % 6) != 0 && !spells.contains(&row.spell) {
                spells.push(row.spell);
            }
        }
        Some(Read {
            opener: parsed.opener,
            guid: parsed.guid,
            spells,
            rank: parsed.rank.unwrap_or(0),
            max_rank: parsed.max_rank.unwrap_or(0),
        })
    }

    /// The player's race and class ids.
    fn player(&self, lua: &Lua) -> Option<(u32, u32)> {
        let token = |function: &str| -> Option<String> {
            let (_, token): (Option<String>, Option<String>) = lua
                .globals()
                .get::<mlua::Function>(function)
                .ok()?
                .call("player")
                .ok()?;
            token.map(|token| token.to_lowercase())
        };
        Some((
            *self.races.get(&token("UnitRace")?)?,
            *self.classes.get(&token("UnitClass")?)?,
        ))
    }

    /// The player's link for the spell that opened the TradeSkill window, or the Craft window
    /// with `craft` (3.3.5's `GetTradeSkillListLink`): the spell's line from its row for the
    /// player's race and class, the player's own rank in it, and the line's rows the player knows;
    /// `None` with no window open, no player, or no row.
    fn link(&self, lua: &Lua, craft: bool) -> Option<String> {
        use benilla_ui::script::pfui_host::{professions, units};
        let spell = professions::opener(lua, craft);
        let opener = self.openers.get(&spell)?;
        let guid = units::player_guid(lua);
        if guid == 0 {
            return None;
        }
        let (race, class) = self.player(lua)?;
        let (line, _) = self
            .by_spell
            .get(&spell)?
            .iter()
            .find(|(_, row)| row.admits(race, class))?;
        let rows = self.lines.get(line)?;
        let (rank, max_rank) = professions::player_rank(lua, *line);
        let known: BTreeSet<u32> = units::known_spells(lua).into_iter().collect();
        Some(format!(
            "|cffffd000|Htrade:{spell}:{rank}:{max_rank}:{guid:X}:{}|h[{}]|h|r",
            bits(rows, &known, race, class),
            opener.name
        ))
    }
}

/// A clicked link's fields, as 3.3.5's reader takes them (`%d:%d:%I64X:`, a field after a
/// malformed one 0); `None` for no opener or no linker.
struct Parsed {
    opener: u32,
    rank: Option<u32>,
    max_rank: Option<u32>,
    guid: u64,
    bits: String,
}

fn parse(link: &str) -> Option<Parsed> {
    let mut fields = link.strip_prefix("trade:")?.split(':');
    let opener = fields.next()?.parse::<u32>().ok().filter(|id| *id != 0)?;
    let rank = fields.next().and_then(|f| f.parse::<u32>().ok());
    let max_rank = rank.and(fields.next()).and_then(|f| f.parse::<u32>().ok());
    let guid = max_rank
        .and(fields.next())
        // `strtoull(…, 16)` takes an optional `0x`.
        .and_then(|f| {
            let f = f
                .strip_prefix("0x")
                .or_else(|| f.strip_prefix("0X"))
                .unwrap_or(f);
            u64::from_str_radix(f, 16).ok()
        })
        .filter(|guid| *guid != 0)?;
    Some(Parsed {
        opener,
        rank,
        max_rank,
        guid,
        bits: link.rsplit(':').next()?.to_string(),
    })
}

/// The links waiting on their linker's name record, by linker; they live as long as the process,
/// as the DLL's copies held with the query.
#[derive(Default)]
struct PendingLinks(HashMap<u64, Vec<String>>);

/// The catalog the name cache's answers open the pending links through.
struct LinkReader(Rc<Catalog>);

/// A name-query answer for `guid` (race id and class token): the links kept for that linker open.
pub fn linker_arrived(lua: &Lua, guid: u64, race: u32, class: Option<&str>) -> mlua::Result<()> {
    let links = pfui_host::session::with(lua, |pending: &mut PendingLinks| pending.0.remove(&guid));
    let Some(links) = links else {
        return Ok(());
    };
    let Some(catalog) = lua.app_data_ref::<LinkReader>().map(|r| r.0.clone()) else {
        return Ok(());
    };
    let Some(class) = class.and_then(|c| catalog.classes.get(&c.to_lowercase()).copied()) else {
        return Ok(());
    };
    for link in links {
        if let Some(parsed) = parse(&link) {
            catalog.show(lua, &parsed, race, class)?;
        }
    }
    Ok(())
}

/// What a clicked link opens.
#[derive(Debug, PartialEq)]
struct Read {
    opener: u32,
    guid: u64,
    spells: Vec<u32>,
    rank: u32,
    max_rank: u32,
}

/// The rows' bits, six to a base64 character, low bit first.
fn bits(rows: &[Row], known: &BTreeSet<u32>, race: u32, class: u32) -> String {
    rows.chunks(6)
        .map(|chunk| {
            let value = chunk.iter().enumerate().fold(0usize, |value, (bit, row)| {
                if known.contains(&row.spell) && row.admits(race, class) {
                    value | 1 << bit
                } else {
                    value
                }
            });
            char::from(BASE64[value])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(spell: u32, race_mask: u32, class_mask: u32) -> Row {
        Row {
            spell,
            race_mask,
            class_mask,
        }
    }

    #[test]
    fn the_bits_are_six_rows_to_a_character_low_bit_first() {
        let rows: Vec<Row> = (1..=8).map(|spell| row(spell, 0, 0)).collect();
        let known = BTreeSet::from([1, 3, 7, 8]);
        // 0b000101 = 5 'F', then rows 7 and 8: 0b11 = 3 'D'.
        assert_eq!(bits(&rows, &known, 1, 1), "FD");
        assert_eq!(bits(&rows, &BTreeSet::new(), 1, 1), "AA");
    }

    fn opener(name: &str, craft_type: f64) -> crate::spell::Spell {
        let mut effects = vec![BTreeMap::new(); 3];
        effects[0].insert("effect", TRADE_SKILL);
        effects[0].insert("miscValue", craft_type);
        crate::spell::Spell {
            name: name.into(),
            rank: String::new(),
            icon: None,
            created_item: 0,
            dispel: 0,
            attributes: 0,
            reagents: Vec::new(),
            effects,
            cast_time: 0,
            min_range: 0.0,
            max_range: 0.0,
            cost: 0,
            power_type: 0,
            funnel: false,
            swing: None,
            school: 0,
            mechanic: 0,
            prevention_type: 0,
            enchant_target: None,
            record: Default::default(),
        }
    }

    #[test]
    fn the_open_windows_link_names_its_opener_the_players_ranks_guid_and_known_rows() {
        use benilla_ui::script::{
            pfui_host::{professions, units},
            SkillEntry, SkillsState, TradeSkillState, UiScript, UnitGuids,
        };
        let mut script = UiScript::new().unwrap();
        crate::install(&script).unwrap();
        let spells = crate::spell::Catalog(BTreeMap::from([
            (3908, opener("Tailoring", 0.0)),
            (7411, opener("Enchanting", 3.0)),
        ]));
        spells.install(script.lua()).unwrap();
        let tailoring = [row(3908, 0, 0), row(2387, 0, 0), row(2393, 0, 0)];
        Catalog {
            lines: BTreeMap::from([(197, tailoring.to_vec())]),
            by_spell: tailoring
                .iter()
                .map(|row| (row.spell, vec![(197, *row)]))
                .collect(),
            races: HashMap::from([("human".into(), 1)]),
            classes: HashMap::from([("mage".into(), 8)]),
            openers: BTreeMap::new(),
        }
        .install(script.lua(), &spells)
        .unwrap();
        script.set_unit_guids(&UnitGuids {
            player: 0x1234,
            ..Default::default()
        });
        units::set_known_spells(script.lua(), [3908, 2387]);
        script
            .run(
                "UnitRace = function() return 'Human', 'Human' end
                 UnitClass = function() return 'Mage', 'MAGE' end
                 assert(GetTradeSkillListLink() == nil)",
            )
            .unwrap();
        // The window shows a linker's 120/150; the link carries the player's own slot, each half
        // plus the permanent bonus.
        script.set_skills(SkillsState {
            entries: vec![SkillEntry {
                skill_id: 197,
                name: "Tailoring".into(),
                value: 70,
                max: 150,
                mono: false,
                temp_bonus: 0,
                perm_bonus: 5,
                min_level: 0,
                cost_index: 0,
                category_id: 11,
                category_name: "Professions".into(),
                category_order: 0,
                description: String::new(),
                abandonable: false,
                step: 1,
                flags: 0,
                tier_id: 0,
            }],
        });
        script.set_trade_skill(Some(TradeSkillState {
            line: 197,
            line_name: "Tailoring".into(),
            rank: 120,
            max_rank: 150,
            recipes: Vec::new(),
        }));
        // No opener recorded: the DLL's spell 0 has no record.
        script
            .run("assert(GetTradeSkillListLink() == nil)")
            .unwrap();
        professions::set_opener(script.lua(), false, 3908);
        professions::set_opener(script.lua(), true, 7411);
        script
            .run(
                r#"
            local link = GetTradeSkillListLink()
            assert(link == "|cffffd000|Htrade:3908:75:155:1234:D|h[Tailoring]|h|r", link)
            assert(GetCraftListLink() == nil and IsTradeSkillLinked() == false)
        "#,
            )
            .unwrap();
        // A line no slot holds links at 0/0.
        script.set_skills(SkillsState::default());
        script
            .run(
                r#"
            local link = GetTradeSkillListLink()
            assert(link == "|cffffd000|Htrade:3908:0:0:1234:D|h[Tailoring]|h|r", link)
        "#,
            )
            .unwrap();
    }

    /// The opener's line is its row for the linker's race and class (the engine's ability
    /// lookup, as ClassicAPI's `ShowLinked` takes it), not its first row.
    #[test]
    fn a_link_reads_the_line_of_the_linkers_race_and_class() {
        let human = vec![row(100, 1, 0), row(101, 0, 0)];
        let orc = vec![row(100, 2, 0), row(201, 0, 0), row(202, 0, 0)];
        let catalog = Catalog {
            lines: BTreeMap::from([(1, human), (2, orc)]),
            by_spell: HashMap::from([(100, vec![(1, row(100, 1, 0)), (2, row(100, 2, 0))])]),
            ..Default::default()
        };
        let spells = |race| {
            catalog
                .read_link("trade:100:1:1:C0FFEE:D", race, 8)
                .map(|read| read.spells)
        };
        assert_eq!(spells(1), Some(vec![100, 101]));
        assert_eq!(spells(2), Some(vec![100, 201]));
        assert_eq!(spells(8), None, "no row for the linker's race");
    }

    #[test]
    fn a_clicked_link_opens_the_linkers_book_and_names_the_linker() {
        use benilla_ui::script::{
            pfui_host::{attributes::ClickAction, professions, units},
            ScriptCall, UiScript, UnitGuids,
        };
        let mut script = UiScript::new().unwrap();
        script.keep_calls();
        crate::install(&script).unwrap();
        let spells = crate::spell::Catalog(BTreeMap::from([(3908, opener("Tailoring", 0.0))]));
        spells.install(script.lua()).unwrap();
        let tailoring: Vec<Row> = [3908, 2387, 2393, 2385, 2386, 2389, 2392]
            .into_iter()
            .map(|spell| row(spell, 0, 0))
            .collect();
        let catalog = Catalog {
            lines: BTreeMap::from([(197, tailoring.clone())]),
            by_spell: tailoring
                .iter()
                .map(|row| (row.spell, vec![(197, *row)]))
                .collect(),
            classes: HashMap::from([("mage".into(), 8)]),
            ..Default::default()
        };
        catalog.install(script.lua(), &spells).unwrap();
        script.set_unit_guids(&UnitGuids {
            player: 3,
            ..Default::default()
        });
        // Rows 1, 2 and 7 known: 0b000011 'D', then 0b1 'B'.
        let read = catalog
            .read_link("trade:3908:120:150:C0FFEE:DB", 1, 8)
            .unwrap();
        assert_eq!(
            read,
            Read {
                opener: 3908,
                guid: 0xC0FFEE,
                spells: vec![3908, 2387, 2392],
                rank: 120,
                max_rank: 150,
            }
        );
        assert_eq!(
            catalog.read_link("trade:3908:120:150:C0FFEE:D", 1, 8),
            None,
            "short bits"
        );
        assert_eq!(
            catalog.read_link("trade:3908:120:150:0:DB", 1, 8),
            None,
            "no linker"
        );
        assert_eq!(
            catalog
                .read_link("trade:3908:120:150:0xC0FFEE:DB", 1, 8)
                .map(|read| read.guid),
            Some(0xC0FFEE),
            "strtoull's 0x"
        );
        script
            .run(
                r#"
            ItemRefTooltip = CreateFrame("GameTooltip", "ItemRefTooltip", UIParent)
            ItemRefTooltip:Show()
            ItemRefTooltip:SetHyperlink("trade:3908:120:150:C0FFEE:DB")
            assert(not ItemRefTooltip:IsShown())
            assert(IsTradeSkillLinked() == false)
        "#,
            )
            .unwrap();
        // The name cache misses the linker: it is asked for, and the link waits on the answer.
        assert_eq!(
            script.take_script_calls(),
            vec![ScriptCall::RecordAsk(
                benilla_ui::script::RecordAsk::TradeLinker(0xC0FFEE)
            )]
        );
        crate::player_cache::observe_name(script.lua(), 0xC0FFEE, "Bob", Some("MAGE"), 1, 0)
            .unwrap();
        assert_eq!(
            script.take_script_calls(),
            vec![ScriptCall::PfuiClick(ClickAction::OpenTradeLink {
                opener: 3908,
                guid: 0xC0FFEE,
                spells: vec![3908, 2387, 2392],
                rank: 120,
                max_rank: 150,
            })]
        );
        professions::set_linked(script.lua(), false, Some(0xC0FFEE));
        script
            .run("local linked = IsTradeSkillLinked() assert(linked == true and IsCraftLinked() == false)")
            .unwrap();
        // The player's own link reads as the player's book.
        professions::set_linked(script.lua(), false, Some(units::player_guid(script.lua())));
        script.run("assert(IsTradeSkillLinked() == false)").unwrap();
    }

    #[test]
    fn a_row_another_race_or_class_holds_is_not_set() {
        let rows = [row(1, 1 << 1, 0), row(2, 0, 1 << 7), row(3, 1, 1 << 7)];
        let known = BTreeSet::from([1, 2, 3]);
        // A human (1) mage (8): row 1 is orcs' only.
        assert_eq!(bits(&rows, &known, 1, 8), "G");
    }
}
