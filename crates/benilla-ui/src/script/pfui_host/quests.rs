//! ClassicAPI's quest functions over the engine's quest log and quest cache. Quest details are a
//! pure cache probe over server templates, separate from the visible log.
//!
//! Every row read goes through the engine's own row reader (`0x4df150`, [`quest_id_of_row`]) over
//! the whole list, the quests a collapsed header folds included, as `quest/Log.h` reads it. The
//! by-quest getters (`GetTitleForQuestID`, `GetNumQuestObjectives`, `GetQuestLogCompletionText`,
//! `GetQuestLogLeaderBoardID`) peek the quest cache without a query, as the DLL's
//! `Quest::Cache::Peek`: the engine's records ([`super::super::QuestRecordView`]), counted and
//! walked as the stock leaderboard walks them. `C_QuestLog.GetInfo` and `GetQuestLogTitle` run the
//! stock `GetQuestLogTitle` the VM had when the layer installed, so an addon's replacement is
//! never read. `GetQuestDialogInfo` reads the open questgiver panel through the host at the call
//! ([`QuestDialogQuery`]).
//!
//! Turtle's completed quests ([`CompletedQuests`]): the server answers the player command
//! `.queststatuses` with `TWQUEST` addon messages, and the app keeps the list in the process's
//! store, asks once per login and again after each turn-in; the four getters exist on a Turtle
//! client alone ([`install_completed`]).
//!
//! Follows ClassicAPI's `quest/TurnedIn.cpp`, `quest/Log.cpp`, `quest/LogEvents.cpp`,
//! `quest/Details.cpp`, `quest/Info.cpp`, `quest/CompletionText.cpp`, `quest/LeaderBoard.cpp`,
//! `quest/Title.cpp`, `quest/Dialog.cpp`, `quest/Completed.cpp`.

use crate::script::binding_abi::{ftol, is_number, number_arg};
use crate::script::live::{ask, LiveQuery};
use crate::script::quest_log::{lines, Line};
use crate::script::{Model, QuestPanel, QuestState, ScriptValue};
use mlua::{Function, Lua, MultiValue, Table, Value};
use std::collections::HashMap;

#[derive(Clone, Default)]
pub struct Requirement {
    pub kind: String,
    pub id: u32,
    pub count: u32,
    pub text: String,
}

#[derive(Clone, Default)]
pub struct Detail {
    pub quest_id: u32,
    pub title: String,
    pub level: u32,
    pub tag: Option<String>,
    pub money: i32,
    pub money_max_level: u32,
    pub reward_spell: u32,
    pub src_item: u32,
    pub flags: u32,
    pub description: String,
    pub objectives: String,
    pub completion: String,
    pub poi: Option<(u32, f32, f32, u32)>,
    pub rewards: Vec<(u32, u32)>,
    pub choices: Vec<(u32, u32)>,
    pub requirements: Vec<Requirement>,
}

#[derive(Default)]
struct Cache(HashMap<u32, Detail>);

/// One slot change, in slot order, as the engine's per-slot observer raises them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    Accepted(u32),
    Removed(u32),
}

#[derive(Default)]
struct Lifecycle {
    slots: Option<Vec<(u32, u8)>>,
    /// Changes not raised yet; an accept waits here until its quest has a log row.
    queue: Vec<Change>,
}

/// The engine's quest slot observer (`0x5ddd80`), which ClassicAPI hooks (`quest/LogEvents.cpp`),
/// slot by slot: a slot that took a quest from empty, or whose quest lost the state byte's `0x02`
/// bit (`0x5dde2a`-`0x5dde34`), is an accept; a slot whose quest left it, cleared or replaced, is a
/// removal. The first snapshot after a login or reload is silent.
pub fn observe_log_slots(lua: &Lua, slots: Vec<(u32, u8)>) {
    let Some(mut life) = lua.app_data_mut::<Lifecycle>() else {
        return;
    };
    if let Some(prior) = life.slots.take() {
        for (i, &(id, state)) in slots.iter().enumerate() {
            let (was, was_state) = prior.get(i).copied().unwrap_or_default();
            let accepted =
                id != 0 && (was == 0 || (id == was && state & 2 == 0 && was_state & 2 != 0));
            if accepted && !life.queue.contains(&Change::Accepted(id)) {
                life.queue.push(Change::Accepted(id));
            }
            if was != 0 && id != was {
                life.queue.retain(|change| *change != Change::Accepted(was));
                life.queue.push(Change::Removed(was));
            }
        }
    }
    life.slots = Some(slots);
}

/// The host calls this after the stock quest-log and acceptance-message feeds, so an accept
/// trails the "Quest accepted" line. An accept whose quest has no log row yet waits for one (the
/// DLL's deferred cache callback); a removal is raised at once. A folded row's index is 0 here
/// because the stock public log has no index for it; its questID remains available to pfUI.
pub fn dispatch_log_events(lua: &Lua) {
    let mut events = Vec::new();
    {
        let Some(mut life) = lua.app_data_mut::<Lifecycle>() else {
            return;
        };
        let model = lua.app_data_ref::<Model>().expect("model");
        life.queue.retain(|change| match *change {
            Change::Removed(id) => {
                events.push(("QUEST_REMOVED", vec![ScriptValue::Int(i64::from(id))]));
                false
            }
            Change::Accepted(id) => {
                let index = model
                    .quest_log
                    .entries
                    .iter()
                    .position(|row| !row.is_header && row.quest_id == id)
                    .map(|index| index as i64 + 1)
                    .or_else(|| model.quest_log.hidden_quest_ids.contains(&id).then_some(0));
                let Some(index) = index else { return true };
                events.push((
                    "QUEST_ACCEPTED",
                    vec![ScriptValue::Int(index), ScriptValue::Int(i64::from(id))],
                ));
                false
            }
        });
    }
    for (name, args) in events {
        super::fire_pfui_event(lua, name, args);
    }
}

/// A successful SMSG_QUESTGIVER_QUEST_COMPLETE, never a dialog close or reward request.
pub fn turned_in(lua: &Lua, id: u32, xp: u32, copper: u32) {
    super::fire_pfui_event(
        lua,
        "QUEST_TURNED_IN",
        vec![id, xp, copper]
            .into_iter()
            .map(|value| ScriptValue::Int(i64::from(value)))
            .collect(),
    );
}

/// Replace the current realm's cache; the host re-feeds it after a VM reload.
pub fn set_details(lua: &Lua, details: impl IntoIterator<Item = Detail>) {
    if let Some(mut cache) = lua.app_data_mut::<Cache>() {
        cache.0 = details
            .into_iter()
            .map(|detail| (detail.quest_id, detail))
            .collect();
    }
}

fn items(lua: &Lua, items: &[(u32, u32)]) -> mlua::Result<Table> {
    let array = lua.create_table()?;
    for &(id, count) in items.iter().filter(|(id, _)| *id != 0) {
        let item = lua.create_table()?;
        item.set("id", id)?;
        item.set("count", count)?;
        array.push(item)?;
    }
    Ok(array)
}

fn data(lua: &Lua, detail: &Detail) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    table.set("questID", detail.quest_id)?;
    table.set("title", detail.title.as_str())?;
    table.set("level", detail.level)?;
    table.set(
        "questType",
        detail.tag.as_deref().filter(|tag| !tag.is_empty()),
    )?;
    table.set("rewardMoney", detail.money.max(0))?;
    table.set(
        "requiredMoney",
        if detail.money < 0 {
            detail.money.unsigned_abs()
        } else {
            0
        },
    )?;
    table.set("rewardMoneyAtMaxLevel", detail.money_max_level)?;
    table.set("rewardSpellID", detail.reward_spell)?;
    table.set("srcItemID", detail.src_item)?;
    table.set("questFlags", detail.flags)?;
    table.set("isSharable", detail.flags & 8 != 0)?;
    table.set("description", detail.description.as_str())?;
    table.set("objectives", detail.objectives.as_str())?;
    table.set("endText", detail.completion.as_str())?;
    if let Some((map, x, y, opt)) = detail.poi.filter(|(map, _, _, _)| *map != 0) {
        let poi = lua.create_table()?;
        poi.set("mapID", map)?;
        poi.set("x", x)?;
        poi.set("y", y)?;
        poi.set("opt", opt)?;
        table.set("poi", poi)?;
    }
    table.set("rewardItems", items(lua, &detail.rewards)?)?;
    table.set("choiceItems", items(lua, &detail.choices)?)?;
    let requirements = lua.create_table()?;
    for req in &detail.requirements {
        let row = lua.create_table()?;
        row.set("kind", req.kind.as_str())?;
        row.set("id", req.id)?;
        row.set("count", req.count)?;
        row.set("text", req.text.as_str())?;
        requirements.push(row)?;
    }
    table.set("requirements", requirements)?;
    Ok(table)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Cache::default());
    lua.set_app_data(Lifecycle::default());
    let namespace = lua.create_table()?;
    namespace.set(
        "GetQuestIDForLogIndex",
        lua.create_function(|lua, index: Value| {
            let index = number_arg(lua, index, "Usage: GetQuestIDForLogIndex(index)")?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(usize::try_from(index)
                .ok()
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| model.quest_log.entries.get(i))
                .map(|entry| if entry.is_header { 0 } else { entry.quest_id }))
        })?,
    )?;
    namespace.set(
        "GetQuestDetails",
        lua.create_function(|lua, id: Value| {
            let id = number_arg(lua, id, "Usage: C_QuestLog.GetQuestDetails(questID)")?;
            let cache = lua.app_data_ref::<Cache>().expect("quest cache");
            u32::try_from(id)
                .ok()
                .and_then(|id| cache.0.get(&id))
                .map(|detail| data(lua, detail))
                .transpose()
        })?,
    )?;
    install_log(lua, &namespace)?;
    install_info(lua, &namespace)?;
    install_cache_reads(lua, &namespace)?;
    namespace.set(
        "GetQuestDialogInfo",
        lua.create_function(|lua, ()| {
            Ok(dialog_info(lua)?.map_or_else(nothing, |info| {
                MultiValue::from_vec(vec![Value::Table(info)])
            }))
        })?,
    )?;
    lua.globals().set("C_QuestLog", namespace)
}

/// No returns, as the DLL's `return 0`.
fn nothing() -> MultiValue {
    MultiValue::new()
}

/// One number.
fn one(n: i64) -> MultiValue {
    MultiValue::from_vec(vec![Value::Integer(n)])
}

/// `GetQuestIdOfRow` (`0x4df150`, the DLL's `Quest::Log::QuestIDForRow`): the quest of 0-based
/// `row`, 0 for a header or a row past the list. The list holds the quests a collapsed header
/// folds at its tail, as the engine's count `[0xbb7478]` does.
fn quest_id_of_row(model: &Model, row: i64) -> u32 {
    usize::try_from(row)
        .ok()
        .and_then(|row| model.quest_log.entries.get(row))
        .filter(|entry| !entry.is_header)
        .map_or(0, |entry| entry.quest_id)
}

/// `Quest::Log::IndexForQuestID`: the 0-based row holding `quest`, `None` for a quest off the log
/// and for 0 or less.
fn row_of_quest(model: &Model, quest: i32) -> Option<usize> {
    if quest <= 0 {
        return None;
    }
    (0..model.quest_log.entries.len())
        .find(|&row| i64::from(quest_id_of_row(model, row as i64)) == i64::from(quest))
}

/// The quest a log getter's optional index names: the row's for a number, 1-based (the DLL's
/// `QuestIDForRow(index - 1)`), else the selected quest's (`[0xbb7480]`), 0 for none.
fn quest_of_index_or_selection(lua: &Lua, model: &Model, index: Value) -> u32 {
    match is_number(lua, index) {
        Some(n) => quest_id_of_row(model, i64::from(ftol(n)) - 1),
        None => model.selected_quest_id().unwrap_or(0),
    }
}

/// `quest/Log.cpp`: the log by quest ID, and whether a player has a quest.
fn install_log(lua: &Lua, namespace: &Table) -> mlua::Result<()> {
    namespace.set(
        "GetLogIndexForQuestID",
        lua.create_function(|lua, quest: Value| {
            let quest = number_arg(lua, quest, "Usage: GetLogIndexForQuestID(questID)")?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(row_of_quest(&model, quest).map_or_else(nothing, |row| one(row as i64 + 1)))
        })?,
    )?;
    // The nearest row above the quest's that is a header (an in-range row reading quest 0).
    namespace.set(
        "GetHeaderIndexForQuest",
        lua.create_function(|lua, quest: Value| {
            let quest = number_arg(lua, quest, "Usage: GetHeaderIndexForQuest(questID)")?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(row_of_quest(&model, quest)
                .and_then(|row| {
                    (0..row)
                        .rev()
                        .find(|&above| quest_id_of_row(&model, above as i64) == 0)
                })
                .map_or_else(nothing, |above| one(above as i64 + 1)))
        })?,
    )?;
    // False, not an error, for a non-number.
    namespace.set(
        "IsOnQuest",
        lua.create_function(|lua, quest: Value| {
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(is_number(lua, quest).is_some_and(|n| row_of_quest(&model, ftol(n)).is_some()))
        })?,
    )?;
    // `Script_IsUnitOnQuest`'s scan of the unit's twenty `PLAYER_QUEST_LOG` slots (`0x4dfebd`) on
    // a held player object, with no group test: false for a non-string unit, a non-number or
    // non-positive quest, a token that names no object and any unit not a player.
    namespace.set(
        "IsUnitOnQuest",
        lua.create_function(|lua, (unit, quest): (Value, Value)| {
            let token = crate::script::binding_abi::optional_string(lua, &unit);
            let quest = is_number(lua, quest).map(ftol);
            let (Some(token), Some(quest)) = (token, quest) else {
                return Ok(false);
            };
            if quest <= 0 {
                return Ok(false);
            }
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(
                crate::script::unit::view(lua, &model, &token).is_some_and(|unit| {
                    unit.has_object && unit.quest_log.iter().any(|slot| slot[0] == quest as u32)
                }),
            )
        })?,
    )?;
    Ok(())
}

/// `quest/Info.cpp`: one log row as 3.80.2's table and 17-value tuple, built from the stock
/// `GetQuestLogTitle`'s six returns as the VM held it at the layer's install.
fn install_info(lua: &Lua, namespace: &Table) -> mlua::Result<()> {
    let stock: Function = lua.globals().get("GetQuestLogTitle")?;
    let engine = stock.clone();
    namespace.set(
        "GetInfo",
        lua.create_function(move |lua, index: Value| {
            let Some((row, out)) = engine_title(lua, &engine, index)? else {
                return Ok(nothing());
            };
            let at = |i: usize| out.get(i).cloned().unwrap_or(Value::Nil);
            let level = lua.coerce_number(at(1))?.unwrap_or(0.0);
            let info = lua.create_table()?;
            info.set("title", at(0))?;
            info.set("questLogIndex", row as i64 + 1)?;
            {
                let model = lua.app_data_ref::<Model>().expect("model");
                info.set("questID", quest_id_of_row(&model, row as i64))?;
            }
            info.set("level", level)?;
            info.set("difficultyLevel", level)?;
            info.set("suggestedGroup", 0)?;
            // Enum.QuestFrequency.Default.
            info.set("frequency", 0)?;
            info.set("isHeader", !at(3).is_nil())?;
            info.set("useMinimalHeader", false)?;
            info.set("sortAsNormalQuest", false)?;
            info.set("isCollapsed", !at(4).is_nil())?;
            for flag in [
                "startEvent",
                "isTask",
                "isBounty",
                "isStory",
                "isScaling",
                "isOnMap",
                "hasLocalPOI",
                "isHidden",
                "isAutoComplete",
                "overridesSortOrder",
            ] {
                info.set(flag, false)?;
            }
            info.set("readyForTranslation", true)?;
            info.set("isInternalOnly", false)?;
            info.set("isAbandonOnDisable", false)?;
            // Enum.QuestClassification.Normal.
            info.set("questClassification", 7)?;
            Ok(MultiValue::from_vec(vec![Value::Table(info)]))
        })?,
    )?;
    namespace.set(
        "GetQuestLogTitle",
        lua.create_function(move |lua, index: Value| {
            let Some((row, out)) = engine_title(lua, &stock, index)? else {
                return Ok(nothing());
            };
            let at = |i: usize| out.get(i).cloned().unwrap_or(Value::Nil);
            let quest = {
                let model = lua.app_data_ref::<Model>().expect("model");
                quest_id_of_row(&model, row as i64)
            };
            let mut values = vec![
                at(0),
                at(1),
                Value::Integer(0),
                Value::Boolean(!at(3).is_nil()),
                Value::Boolean(!at(4).is_nil()),
                at(5),
                Value::Integer(0),
                Value::Integer(i64::from(quest)),
            ];
            // startEvent, displayQuestID, isOnMap, hasLocalPOI, isTask, isBounty, isStory,
            // isHidden, isScaling.
            values.extend(std::iter::repeat_n(Value::Boolean(false), 9));
            Ok(MultiValue::from_vec(values))
        })?,
    )?;
    Ok(())
}

/// The DLL's `RunEngineTitle`: a number naming a row of the whole list, then the stock
/// `GetQuestLogTitle` on it; the 0-based row and the six returns, `None` for anything else.
fn engine_title(
    lua: &Lua,
    stock: &Function,
    index: Value,
) -> mlua::Result<Option<(usize, Vec<Value>)>> {
    let Some(n) = is_number(lua, index) else {
        return Ok(None);
    };
    let row = i64::from(ftol(n)) - 1;
    let rows = lua
        .app_data_ref::<Model>()
        .expect("model")
        .quest_log
        .entries
        .len();
    if row < 0 || row >= rows as i64 {
        return Ok(None);
    }
    let out: MultiValue = stock.call(row + 1)?;
    Ok(Some((row as usize, out.into_vec())))
}

/// The quest cache peeked without a query (`quest/Title.cpp`, `quest/Details.cpp`,
/// `quest/CompletionText.cpp`, `quest/LeaderBoard.cpp`).
fn install_cache_reads(lua: &Lua, namespace: &Table) -> mlua::Result<()> {
    // Nil for a quest not cached and for a record with an empty title.
    namespace.set(
        "GetTitleForQuestID",
        lua.create_function(|lua, quest: Value| {
            let quest = number_arg(lua, quest, "Usage: C_QuestLog.GetTitleForQuestID(questID)")?;
            let model = lua.app_data_ref::<Model>().expect("model");
            let title = u32::try_from(quest)
                .ok()
                .filter(|quest| *quest > 0)
                .and_then(|quest| model.quest_store.records.get(&quest))
                .map(|record| record.title.as_str())
                .filter(|title| !title.is_empty());
            match title {
                Some(title) => Ok(MultiValue::from_vec(vec![Value::String(
                    lua.create_string(title)?,
                )])),
                None => Ok(nothing()),
            }
        })?,
    )?;
    // `GetNumQuestLeaderBoards`' count (`0x4e0000`) by quest ID: the event line, the creature and
    // object slots, the item slots past the quest's own item, the reputation line.
    namespace.set(
        "GetNumQuestObjectives",
        lua.create_function(|lua, quest: Value| {
            let quest = number_arg(
                lua,
                quest,
                "Usage: C_QuestLog.GetNumQuestObjectives(questID)",
            )?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(u32::try_from(quest)
                .ok()
                .filter(|quest| *quest > 0)
                .and_then(|quest| model.quest_store.records.get(&quest))
                .map_or_else(nothing, |record| one(lines(record).count() as i64)))
        })?,
    )?;
    let g = lua.globals();
    // The objectives text of the row's quest or the selected one, expanded for the player: the
    // 1.12 quest record carries no completion text, so the DLL always takes its objectives branch.
    // Deviation: the DLL expands into `GetQuestLogQuestText`'s 0x400-byte buffer, cutting a longer
    // text at 1,023 bytes; the layer expands as this client's `GetQuestLogQuestText` does, whole.
    g.set(
        "GetQuestLogCompletionText",
        lua.create_function(|lua, index: Value| {
            let objectives = {
                let model = lua.app_data_ref::<Model>().expect("model");
                let quest = quest_of_index_or_selection(lua, &model, index);
                match model.quest_store.records.get(&quest) {
                    Some(record) => record.objectives_text.clone(),
                    None => return Ok(nothing()),
                }
            };
            let (_, text) = crate::script::quest_live::text(lua, "", &objectives);
            Ok(MultiValue::from_vec(vec![Value::String(
                lua.create_string(&text)?,
            )]))
        })?,
    )?;
    // The ID and kind of the objective `GetQuestLogLeaderBoard` shows at the same indices, walked
    // as `0x4e0110` walks them; the event and reputation lines have none.
    g.set(
        "GetQuestLogLeaderBoardID",
        lua.create_function(|lua, (objective, index): (Value, Value)| {
            let objective = number_arg(
                lua,
                objective,
                "Usage: GetQuestLogLeaderBoardID(objectiveIndex [, questIndex])",
            )?;
            if objective < 1 {
                return Ok(nothing());
            }
            let model = lua.app_data_ref::<Model>().expect("model");
            let quest = quest_of_index_or_selection(lua, &model, index);
            let Some(record) = model.quest_store.records.get(&quest) else {
                return Ok(nothing());
            };
            let (id, kind) = match lines(record).nth(objective as usize - 1) {
                Some(Line::Creature(slot)) => {
                    let raw = record.objectives[slot].creature_or_go;
                    // A GameObject's entry carries the top bit on the wire, which the engine's
                    // leaderboard masks off before its object cache lookup (`and edx, 0x7fffffff`
                    // at `0x4e0390`).
                    // Deviation: the DLL negates the signed field instead (`-npcOrGo`), which
                    // answers `0x80000000 - entry` for a GameObject; the layer answers the entry
                    // (CLASSICAPI-FINDINGS 19).
                    if raw & GO_OBJECTIVE_BIT != 0 {
                        (raw & !GO_OBJECTIVE_BIT, "object")
                    } else {
                        (raw, "monster")
                    }
                }
                Some(Line::Item(slot)) => (record.objectives[slot].item_id, "item"),
                _ => return Ok(nothing()),
            };
            Ok(MultiValue::from_vec(vec![
                Value::Integer(i64::from(id)),
                Value::String(lua.create_string(kind)?),
            ]))
        })?,
    )?;
    Ok(())
}

/// The top bit a GameObject objective's entry carries in the quest record (vmangos and
/// tortoise-wow send `entry | 0x80000000`).
pub const GO_OBJECTIVE_BIT: u32 = 0x8000_0000;

/// The open questgiver panel as `quest/Dialog.cpp` reads it, asked of the host at the call.
pub struct QuestDialogQuery;

/// The questgiver panel's cells: its source, its quest and the stock getters' cells.
#[derive(Clone, Debug)]
pub struct QuestDialog {
    /// The panel's source (`[0xbe0810]`), which the close zeroes before `QUEST_FINISHED`.
    pub giver: u64,
    /// The last panel's quest (`[0xbe081c]`), 0 for a greeting.
    pub quest_id: u32,
    /// The texts, money, panel kind and `IsQuestCompletable` as the stock getters read them now.
    pub state: QuestState,
    /// The reward spell's id (`[0xbe0830]`), 0 for none.
    pub reward_spell: u32,
    /// `(item, count)` per wire row, in row order, rows with no item included.
    pub rewards: Vec<(u32, u32)>,
    pub choices: Vec<(u32, u32)>,
    pub required: Vec<(u32, u32)>,
}

impl LiveQuery for QuestDialogQuery {
    type Answer = Option<QuestDialog>;
}

/// The quest of the open detail, progress or reward panel (Nampower's `GetQuestDialogQuestId`).
pub fn dialog_quest(lua: &Lua) -> Option<u32> {
    let dialog = ask(lua, &QuestDialogQuery).flatten()?;
    (dialog.giver != 0 && dialog.state.panel != QuestPanel::Greeting && dialog.quest_id != 0)
        .then_some(dialog.quest_id)
}

/// The displayed log rows' quests in row order, headers left out (Nampower's
/// `GetQuestLogQuestIds`).
pub fn displayed_quests(lua: &Lua) -> Vec<u32> {
    let model = lua.app_data_ref::<Model>().expect("model");
    let rows = model.quest_log.entries.iter();
    rows.filter(|row| !row.is_header && row.quest_id != 0)
        .map(|row| row.quest_id)
        .collect()
}

/// `C_QuestLog.GetQuestDialogInfo()`: nil without a live session (a zero source) and for a quest
/// panel with no quest; each panel's own fields alone, as the publishers leave the others stale.
fn dialog_info(lua: &Lua) -> mlua::Result<Option<Table>> {
    let Some(dialog) = ask(lua, &QuestDialogQuery).flatten() else {
        return Ok(None);
    };
    let panel = dialog.state.panel;
    if dialog.giver == 0 || (panel != QuestPanel::Greeting && dialog.quest_id == 0) {
        return Ok(None);
    }
    let state = &dialog.state;
    let info = lua.create_table()?;
    info.set(
        "questGiverGUID",
        super::guid_events::guid_string(dialog.giver),
    )?;
    let (kind, text) = match panel {
        QuestPanel::Greeting => (0, &state.greeting),
        QuestPanel::Detail => (1, &state.quest_text),
        QuestPanel::Progress => (2, &state.progress_text),
        QuestPanel::Reward => (3, &state.reward_text),
    };
    info.set("panelType", kind)?;
    info.set("text", text.as_str())?;
    if panel == QuestPanel::Greeting {
        return Ok(Some(info));
    }
    info.set("questID", dialog.quest_id)?;
    info.set("title", state.title.as_str())?;
    info.set("requiredMoney", state.required_money)?;
    if panel == QuestPanel::Detail {
        info.set("objectives", state.objectives.as_str())?;
    }
    if matches!(panel, QuestPanel::Detail | QuestPanel::Reward) {
        info.set("rewardMoney", state.reward_money)?;
        info.set("rewardSpellID", dialog.reward_spell)?;
        info.set("rewardItems", items(lua, &dialog.rewards)?)?;
        info.set("choiceItems", items(lua, &dialog.choices)?)?;
    } else {
        info.set("requiredItems", items(lua, &dialog.required)?)?;
        info.set("isCompletable", state.completable)?;
    }
    Ok(Some(info))
}

/// The prefix of the server's answer to `.queststatuses`: the addon prefix `TWQUEST` and its TAB.
pub const TWQUEST: &str = "TWQUEST\t";

/// `HandleQuestStatusesCommand`'s `MaxMessageSize`: the server sends a message once its IDs reach
/// this many characters and always sends what is left last, so a shorter message ends the answer.
const MESSAGE_SPLIT: usize = 2000;

/// Turtle's completed quests (`quest/Completed.cpp`), in the process's store: replaced by every
/// complete answer, whoever asked, with a quest turned in since added at once, kept through a
/// `/reload` and emptied at the next login.
#[derive(Default)]
pub struct CompletedQuests {
    /// Sorted and unique.
    completed: Vec<u32>,
    /// The IDs of the answer being received, which replace [`Self::completed`] at its last message.
    incoming: Vec<u32>,
    /// The complete answers taken: each raises `QUEST_QUERY_COMPLETE` once.
    answers: u64,
}

impl CompletedQuests {
    /// `SMSG_LOGIN_VERIFY_WORLD`: the list and any answer under way go.
    pub fn login(&mut self) {
        self.completed.clear();
        self.incoming.clear();
    }

    /// A turn-in the server confirmed, added before the server is asked again: only the server
    /// knows a repeatable quest, which its answer leaves out.
    pub fn turned_in(&mut self, quest: u32) {
        if let Err(at) = self.completed.binary_search(&quest) {
            self.completed.insert(at, quest);
        }
    }

    /// One answer message's text past [`TWQUEST`]: its IDs, each a run of digits, then, for the
    /// last message, the answer in place of the list. Whether it ended an answer.
    pub fn message(&mut self, ids: &str) -> bool {
        let mut id: u32 = 0;
        for byte in ids.bytes() {
            if byte.is_ascii_digit() {
                id = id.wrapping_mul(10).wrapping_add(u32::from(byte - b'0'));
            } else {
                if id != 0 {
                    self.incoming.push(id);
                }
                id = 0;
            }
        }
        if id != 0 {
            self.incoming.push(id);
        }
        if ids.len() >= MESSAGE_SPLIT {
            return false;
        }
        let mut answer = std::mem::take(&mut self.incoming);
        answer.sort_unstable();
        answer.dedup();
        self.completed = answer;
        self.answers += 1;
        true
    }

    /// The complete answers taken so far.
    pub fn answers(&self) -> u64 {
        self.answers
    }

    /// The list, lowest first.
    pub fn ids(&self) -> &[u32] {
        &self.completed
    }
}

/// The list as the getters read it now.
fn completed(lua: &Lua) -> Vec<u32> {
    super::session::with(lua, |c: &mut CompletedQuests| c.completed.clone())
}

/// `QUEST_QUERY_COMPLETE`, once per complete answer, after the list took it.
pub fn query_complete(lua: &Lua) {
    super::fire_pfui_event(lua, "QUEST_QUERY_COMPLETE", Vec::new());
}

/// `quest/Completed.cpp`'s four functions, which the DLL registers on a Turtle client alone
/// (`Turtle::Detected()`): elsewhere the request would reach guild chat. The app installs them in
/// its Turtle build, beside the `ClassicAPI` table's copies.
pub fn install_completed(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    // 3.3.5's `Script_QueryQuestsCompleted` (`0x5b1bb0`): the request every time, nothing awaited.
    let query = lua.create_function(|lua, ()| {
        crate::script::calls::submit(
            lua,
            crate::script::ScriptCall::Session(crate::script::SessionRequest::QueryQuestsCompleted),
        )
    })?;
    // 3.3.5's `Script_GetQuestsCompleted` (`0x5b5290`): `[questID] = true` into the table
    // argument, through its metamethods, or into a new table.
    let get = lua.create_function(|lua, table: Value| {
        let table = match table {
            Value::Table(table) => table,
            _ => lua.create_table()?,
        };
        for id in completed(lua) {
            table.set(id, true)?;
        }
        Ok(table)
    })?;
    let flagged = lua.create_function(|lua, quest: Value| {
        let Some(quest) = is_number(lua, quest) else {
            return Err(mlua::Error::runtime(
                "Usage: C_QuestLog.IsQuestFlaggedCompleted(questID)",
            ));
        };
        Ok((1.0..=4_294_967_295.0).contains(&quest)
            && completed(lua).binary_search(&(quest as u32)).is_ok())
    })?;
    let all = lua.create_function(|lua, ()| lua.create_sequence_from(completed(lua)))?;
    g.set("QueryQuestsCompleted", query.clone())?;
    g.set("GetQuestsCompleted", get.clone())?;
    let namespace: Table = g.get("C_QuestLog")?;
    namespace.set("IsQuestFlaggedCompleted", flagged.clone())?;
    namespace.set("GetAllCompletedQuestIDs", all.clone())?;
    // `MirrorRegistration`, as each registration copies itself into the `ClassicAPI` table.
    if let Value::Table(mirror) = g.raw_get::<Value>("ClassicAPI")? {
        mirror.raw_set("QueryQuestsCompleted", query)?;
        mirror.raw_set("GetQuestsCompleted", get)?;
        let sub = match mirror.raw_get::<Value>("C_QuestLog")? {
            Value::Table(sub) => sub,
            _ => {
                let sub = lua.create_table()?;
                mirror.raw_set("C_QuestLog", &sub)?;
                sub
            }
        };
        sub.raw_set("IsQuestFlaggedCompleted", flagged)?;
        sub.raw_set("GetAllCompletedQuestIDs", all)?;
    }
    Ok(())
}
