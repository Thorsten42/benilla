//! ClassicAPI's talent previews: points planned on the client and learned in one call.
//!
//! The plan maps a talent to a planned rank above the rank it has learned; the learned rank is
//! read live, as `GetTalentInfo` reads it (`0x4f3200`). `AddPreviewTalentPoints` applies 3.3.5's
//! rules (`ValidatePreviewTalentPoints`, `0x5c73d0`) to the planned state: free points left after
//! the plan, five points per tier, prerequisites at their planned rank, a rank between the learned
//! one and the last, and a removal that strands neither a planned talent that needs this one nor
//! a higher tier. Each change of the planned total raises `PREVIEW_TALENT_POINTS_CHANGED`.
//! `LearnPreviewTalents` sends 1.12's `CMSG_LEARN_TALENT` once per planned talent with its planned
//! rank, tab by tab in tier order, a same-tier prerequisite first. The plan belongs to the
//! character it was made on and is dropped when the free talent points change. 1.12 has one
//! talent group and no pet talents: anything but the player's group 1 has no plan.
//!
//! `C_SpecializationInfo.GetTalentInfo(query)` and `.GetTalentPrereqs` answer the learned and the
//! planned ranks; `GameTooltip:SetTalent(tab, index, isInspect, isPet, groupIndex, isPreview)`
//! builds the tooltip of the planned rank, with `TALENT_TOOLTIP_ADDPREVIEWPOINT` in place of the
//! learn line. Follows ClassicAPI's `talent/Preview.cpp`, `talent/PreviewTooltip.cpp`.
// The plan is dropped where the free talent points change: in the points watcher `0x4c7000`,
// ahead of `CHARACTER_POINTS_CHANGED`'s walk (the event's before-walk pass), so a handler of the
// event reads the dropped plan. A read checks the same again, and drops another character's plan.

use std::collections::HashMap;

use mlua::{Function, Lua, MultiValue, Table, Value};

use crate::script::binding_abi::{self, flag};
use crate::script::talent::{self, TalentCall, TalentReq, TalentTabView, TalentView};
use crate::script::{Model, ScriptCall, ScriptValue};

/// Points a tab needs per tier before the next one opens.
const POINTS_PER_TIER: u32 = 5;
/// `Talent.dbc` tiers run 0 to 6.
const MAX_TIERS: usize = 16;

/// The plan: talent id to planned rank, for the talents planned above their learned rank.
#[derive(Default)]
struct Plan {
    /// The character the plan was made on.
    owner: u64,
    /// The free talent points the plan was made against.
    basis: u32,
    planned: HashMap<u32, u32>,
}

/// The player's tabs and talents as they stand now.
struct Tree {
    tabs: Vec<TalentTabView>,
    talents: Vec<Vec<TalentView>>,
    free: u32,
}

fn free_points(lua: &Lua) -> u32 {
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    talent::character_points(lua, &model).0
}

/// The plan as of now, `false` with no player: another character's plan is dropped, and so is
/// one whose free points moved.
fn refresh(lua: &Lua) -> bool {
    let guid = super::units::player_guid(lua);
    if guid == 0 {
        return false;
    }
    let free = free_points(lua);
    let mut plan = lua.app_data_mut::<Plan>().expect("installed");
    if plan.owner != guid || plan.basis != free {
        plan.planned.clear();
        plan.owner = guid;
        plan.basis = free;
    }
    true
}

fn planned(lua: &Lua) -> HashMap<u32, u32> {
    lua.app_data_ref::<Plan>()
        .expect("installed")
        .planned
        .clone()
}

fn tree(lua: &Lua) -> Tree {
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    let tabs = talent::tabs(lua, &model);
    let talents = (1..=tabs.len())
        .map(|tab| talent::tab_talents(lua, &model, tab))
        .collect();
    let free = talent::character_points(lua, &model).0;
    Tree {
        tabs,
        talents,
        free,
    }
}

/// The rank the plan shows: the planned rank, else the learned one.
fn preview_rank(plan: &HashMap<u32, u32>, t: &TalentView) -> u32 {
    plan.get(&t.talent_id)
        .copied()
        .filter(|&r| r > t.rank)
        .unwrap_or(t.rank)
}

/// A prerequisite's row: 1.12's prerequisites lie in the talent's own tab, at a tier and column.
fn row_at(tab: &[TalentView], tier: u32, column: u32) -> Option<&TalentView> {
    tab.iter().find(|t| t.tier == tier && t.column == column)
}

fn tab_planned(plan: &HashMap<u32, u32>, tab: &[TalentView]) -> u32 {
    tab.iter().map(|t| preview_rank(plan, t) - t.rank).sum()
}

fn group_planned(plan: &HashMap<u32, u32>, tree: &Tree) -> u32 {
    tree.talents.iter().map(|tab| tab_planned(plan, tab)).sum()
}

/// `ValidatePreviewTalentPoints`: the change `points` makes to the planned rank of the 0-based
/// talent, `None` when the rules refuse it or nothing moves.
fn validate(
    plan: &HashMap<u32, u32>,
    tree: &Tree,
    tab: usize,
    index: usize,
    points: i64,
) -> Option<i64> {
    let talents = tree.talents.get(tab)?;
    let t = talents.get(index)?;
    if points == 0 {
        return None;
    }
    if points > 0 && i64::from(tree.free) - i64::from(group_planned(plan, tree)) <= 0 {
        return None;
    }
    let tier = t.tier.saturating_sub(1);
    let spent = tree.tabs.get(tab).map_or(0, |v| v.points_spent) + tab_planned(plan, talents);
    if spent < tier * POINTS_PER_TIER {
        return None;
    }
    for p in &t.prereqs {
        if row_at(talents, p.tier, p.column).is_some_and(|r| preview_rank(plan, r) < p.rank) {
            return None;
        }
    }
    let rank = i64::from(t.rank);
    let preview = i64::from(preview_rank(plan, t));
    let room = i64::from(t.max_rank) - rank;
    let new_rank = rank + (preview + points - rank).clamp(0, room.max(0));
    let change = new_rank - preview;
    if change == 0 {
        return None;
    }
    if change > 0 {
        return Some(change);
    }
    // A planned talent that needs this one at its present rank.
    for other in talents {
        if preview_rank(plan, other) == 0 {
            continue;
        }
        for p in &other.prereqs {
            if p.tier == t.tier && p.column == t.column && preview + change < i64::from(p.rank) {
                return None;
            }
        }
    }
    // A higher tier with points that would no longer have enough below it.
    let mut tier_spent = [0i64; MAX_TIERS];
    for other in talents {
        if let Some(slot) = tier_spent.get_mut(other.tier.saturating_sub(1) as usize) {
            *slot += i64::from(preview_rank(plan, other));
        }
    }
    let mut total = 0;
    for (at, &spent) in tier_spent.iter().enumerate() {
        total += spent + if at == tier as usize { change } else { 0 };
        if spent > 0 && at > tier as usize && total - spent < (POINTS_PER_TIER as usize * at) as i64
        {
            return None;
        }
    }
    Some(change)
}

/// Whether one more point can be planned in the 0-based talent.
fn can_add(plan: &HashMap<u32, u32>, tree: &Tree, tab: usize, index: usize) -> bool {
    validate(plan, tree, tab, index, 1).is_some()
}

fn fire_changed(lua: &Lua, talent: i64, tab: i64, before: u32, after: u32) {
    if before != after {
        super::fire_pfui_event(
            lua,
            "PREVIEW_TALENT_POINTS_CHANGED",
            vec![
                ScriptValue::Int(talent),
                ScriptValue::Int(tab),
                ScriptValue::Int(1),
                ScriptValue::Int(i64::from(after) - i64::from(before)),
            ],
        );
    }
}

fn truthy(v: &Value) -> bool {
    !matches!(v, Value::Nil | Value::Boolean(false))
}

/// 3.3.5's group arguments: a set `isPet`, or a number other than 1 for the group, names no plan.
fn is_player_group(lua: &Lua, is_pet: &Value, group: Value) -> bool {
    !truthy(is_pet) && binding_abi::is_number(lua, group).is_none_or(|g| g.trunc() == 1.0)
}

/// A 1-based index argument read 0-based, `None` for zero or less.
fn index0(n: i32) -> Option<usize> {
    usize::try_from(n).ok()?.checked_sub(1)
}

fn add_points(lua: &Lua, args: MultiValue) -> mlua::Result<()> {
    const USAGE: &str =
        "Usage: AddPreviewTalentPoints(tabIndex, talentIndex, points[, isPet[, groupIndex]])";
    let mut args = args.into_iter();
    let mut next = || args.next().unwrap_or(Value::Nil);
    let (tab, index, points) = (next(), next(), next());
    let (is_pet, group) = (next(), next());
    let tab = binding_abi::number_arg(lua, tab, USAGE)?;
    let index = binding_abi::number_arg(lua, index, USAGE)?;
    let points = binding_abi::number_arg(lua, points, USAGE)?;
    if !refresh(lua) || !is_player_group(lua, &is_pet, group) {
        return Ok(());
    }
    let (Some(tab0), Some(index0)) = (index0(tab), index0(index)) else {
        return Ok(());
    };
    let tree = tree(lua);
    let Some(t) = tree.talents.get(tab0).and_then(|t| t.get(index0)) else {
        return Ok(());
    };
    let mut plan = planned(lua);
    let before = group_planned(&plan, &tree);
    if let Some(change) = validate(&plan, &tree, tab0, index0, i64::from(points)) {
        let rank = (i64::from(preview_rank(&plan, t)) + change) as u32;
        if rank > t.rank {
            plan.insert(t.talent_id, rank);
        } else {
            plan.remove(&t.talent_id);
        }
        lua.app_data_mut::<Plan>().expect("installed").planned = plan.clone();
    }
    let after = group_planned(&plan, &tree);
    fire_changed(lua, i64::from(index), i64::from(tab), before, after);
    Ok(())
}

fn reset_tab(lua: &Lua, (tab, is_pet, group): (Value, Value, Value)) -> mlua::Result<()> {
    let tab = binding_abi::number_arg(
        lua,
        tab,
        "Usage: ResetPreviewTalentPoints(tabIndex[, isPet[, groupIndex]])",
    )?;
    if !refresh(lua) || !is_player_group(lua, &is_pet, group) {
        return Ok(());
    }
    let tree = tree(lua);
    let Some(talents) = index0(tab).and_then(|t| tree.talents.get(t)) else {
        return Ok(());
    };
    let mut plan = planned(lua);
    let before = group_planned(&plan, &tree);
    for t in talents {
        plan.remove(&t.talent_id);
    }
    let after = group_planned(&plan, &tree);
    lua.app_data_mut::<Plan>().expect("installed").planned = plan;
    fire_changed(lua, 0, i64::from(tab), before, after);
    Ok(())
}

fn reset_group(lua: &Lua, (is_pet, group): (Value, Value)) -> mlua::Result<()> {
    if !refresh(lua) || !is_player_group(lua, &is_pet, group) {
        return Ok(());
    }
    let before = group_planned(&planned(lua), &tree(lua));
    lua.app_data_mut::<Plan>()
        .expect("installed")
        .planned
        .clear();
    fire_changed(lua, 0, 0, before, 0);
    Ok(())
}

fn tab_spent(lua: &Lua, (tab, is_pet, group): (Value, Value, Value)) -> mlua::Result<i64> {
    let tab = binding_abi::number_arg(
        lua,
        tab,
        "Usage: GetPreviewTalentPointsSpent(tabIndex[, isPet[, groupIndex]])",
    )?;
    if !refresh(lua) || !is_player_group(lua, &is_pet, group) {
        return Ok(0);
    }
    let plan = planned(lua);
    if plan.is_empty() {
        return Ok(0);
    }
    let talents = index0(tab).map_or_else(Vec::new, |t| {
        let model = lua.app_data_ref::<Model>().expect("model app_data");
        talent::tab_talents(lua, &model, t + 1)
    });
    Ok(i64::from(tab_planned(&plan, &talents)))
}

fn group_spent(lua: &Lua, (is_pet, group): (Value, Value)) -> mlua::Result<i64> {
    if !refresh(lua) || !is_player_group(lua, &is_pet, group) {
        return Ok(0);
    }
    let plan = planned(lua);
    if plan.is_empty() {
        return Ok(0);
    }
    Ok(i64::from(group_planned(&plan, &tree(lua))))
}

/// `CMSG_LEARN_TALENT` for each planned talent, tab by tab, tier by tier, a talent whose
/// prerequisite in the tab is still unsent waiting for it: the server checks each request against
/// what it has learned so far, and answers a rejected one with nothing.
fn learn(lua: &Lua, is_pet: Value) -> mlua::Result<()> {
    if truthy(&is_pet) || !refresh(lua) {
        return Ok(());
    }
    let plan = planned(lua);
    let tree = tree(lua);
    if group_planned(&plan, &tree) == 0 {
        return Ok(());
    }
    let mut sends = Vec::new();
    for talents in &tree.talents {
        let mut pending: Vec<(&TalentView, u32, bool)> = talents
            .iter()
            .filter_map(|t| {
                let rank = preview_rank(&plan, t);
                (rank > t.rank).then_some((t, rank, false))
            })
            .collect();
        for tier in 1..=MAX_TIERS as u32 {
            let mut progress = true;
            while progress {
                progress = false;
                for i in 0..pending.len() {
                    let (t, rank, sent) = pending[i];
                    let waits = t.prereqs.iter().any(|p| {
                        pending
                            .iter()
                            .any(|(o, _, s)| !s && o.tier == p.tier && o.column == p.column)
                    });
                    if sent || t.tier != tier || waits {
                        continue;
                    }
                    sends.push(TalentCall::Learn {
                        talent_id: t.talent_id,
                        rank: rank - 1,
                    });
                    pending[i].2 = true;
                    progress = true;
                }
            }
        }
    }
    for call in sends {
        crate::script::calls::submit(lua, ScriptCall::Talent(call))?;
    }
    Ok(())
}

/// A query field's number, `default` when it holds none.
fn field_number(lua: &Lua, query: &Table, key: &str, default: f64) -> f64 {
    query
        .raw_get::<Value>(key)
        .ok()
        .and_then(|v| binding_abi::is_number(lua, v))
        .unwrap_or(default)
}

/// The talent a `TalentInfoQuery` names: its `specializationIndex` with a `talentIndex`, or with
/// a `tier` and `column`.
fn query_row(lua: &Lua, query: &Table) -> Option<(usize, usize)> {
    let tab = index0(field_number(lua, query, "specializationIndex", 0.0) as i32)?;
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    let talents = talent::tab_talents(lua, &model, tab + 1);
    let index = field_number(lua, query, "talentIndex", 0.0) as i32;
    if index > 0 {
        return (index as usize <= talents.len()).then_some((tab, index as usize - 1));
    }
    let tier = field_number(lua, query, "tier", 0.0) as i32;
    let column = field_number(lua, query, "column", 0.0) as i32;
    let at = talents.iter().position(|t| {
        i64::from(t.tier) == i64::from(tier) && i64::from(t.column) == i64::from(column)
    })?;
    Some((tab, at))
}

fn info(lua: &Lua, query: Value) -> mlua::Result<Value> {
    let Value::Table(query) = query else {
        return Err(mlua::Error::runtime(
            "Usage: local result = C_SpecializationInfo.GetTalentInfo(query)",
        ));
    };
    let flag_of = |key: &str| query.raw_get::<Value>(key).is_ok_and(|v| truthy(&v));
    if flag_of("isInspect") || flag_of("isPet") {
        return Ok(Value::Nil);
    }
    if field_number(lua, &query, "groupIndex", 1.0) != 1.0 || !refresh(lua) {
        return Ok(Value::Nil);
    }
    let Some((tab, index)) = query_row(lua, &query) else {
        return Ok(Value::Nil);
    };
    let t = {
        let model = lua.app_data_ref::<Model>().expect("model app_data");
        talent::talent_at(lua, &model, tab + 1, index + 1)
    };
    // No spell record, no name: no answer.
    let Some(t) = t.filter(|t| !t.name.is_empty()) else {
        return Ok(Value::Nil);
    };
    let plan = planned(lua);
    let out = lua.create_table()?;
    out.set("talentID", t.talent_id)?;
    out.set("name", t.name.as_str())?;
    if let Some(icon) = &t.texture {
        out.set("icon", icon.as_str())?;
    }
    out.set("tier", t.tier)?;
    out.set("column", t.column)?;
    out.set("rank", t.rank)?;
    out.set("maxRank", t.max_rank)?;
    out.set("meetsPrereq", t.meets_prereq)?;
    out.set("previewRank", preview_rank(&plan, &t))?;
    out.set("meetsPreviewPrereq", t.meets_prereq)?;
    out.set("isExceptional", t.exceptional)?;
    Ok(Value::Table(out))
}

/// 3.3.5's `GetTalentPrereqs` (`0x5c7ed0`): per prerequisite its tier and column, then 1 or nil
/// for whether its learned and its planned rank reach the rank needed.
fn prereqs(lua: &Lua, args: MultiValue) -> mlua::Result<MultiValue> {
    const USAGE: &str = "Usage: C_SpecializationInfo.GetTalentPrereqs(tabIndex, talentIndex[, \
                         isInspect[, isPet[, groupIndex]]])";
    let mut args = args.into_iter();
    let mut next = || args.next().unwrap_or(Value::Nil);
    let (tab, index, inspect, is_pet, group) = (next(), next(), next(), next(), next());
    let tab = binding_abi::number_arg(lua, tab, USAGE)?;
    let index = binding_abi::number_arg(lua, index, USAGE)?;
    let (Some(tab), Some(index)) = (index0(tab), index0(index)) else {
        return Ok(MultiValue::new());
    };
    let talents = {
        let model = lua.app_data_ref::<Model>().expect("model app_data");
        talent::tab_talents(lua, &model, tab + 1)
    };
    let Some(t) = talents.get(index) else {
        return Ok(MultiValue::new());
    };
    let known = refresh(lua) && !truthy(&inspect) && is_player_group(lua, &is_pet, group);
    let plan = planned(lua);
    let mut out = Vec::new();
    for p in &t.prereqs {
        let row = row_at(&talents, p.tier, p.column);
        out.push(Value::Integer(i64::from(p.tier)));
        out.push(Value::Integer(i64::from(p.column)));
        out.push(flag(known && row.is_some_and(|r| r.rank >= p.rank)));
        out.push(flag(
            known && row.is_some_and(|r| preview_rank(&plan, r) >= p.rank),
        ));
    }
    Ok(MultiValue::from_vec(out))
}

/// The talent as the plan shows it: its planned rank, that rank's spells, and the requirement
/// lines of the planned state (prerequisites at their planned ranks, the tab with its planned
/// points); the required spell stays the learned state's.
fn planned_view(plan: &HashMap<u32, u32>, tree: &Tree, tab: usize, t: &TalentView) -> TalentView {
    let talents = &tree.talents[tab];
    let rank = preview_rank(plan, t);
    let mut v = t.clone();
    v.rank = rank;
    v.display_spell = t
        .ranks
        .get(rank.max(1) as usize - 1)
        .copied()
        .unwrap_or(t.display_spell);
    v.next_spell = if rank > 0 && rank < t.max_rank {
        t.ranks.get(rank as usize).copied().unwrap_or(0)
    } else {
        0
    };
    v.reqs.clear();
    if rank == 0 {
        for p in &t.prereqs {
            // The prerequisite's name is its displayed rank's, which every rank shares.
            if let Some(r) = row_at(talents, p.tier, p.column) {
                if preview_rank(plan, r) < p.rank {
                    v.reqs.push(TalentReq::Prereq {
                        rank: p.rank,
                        name: r.name.clone(),
                    });
                }
            }
        }
        let need = t.tier.saturating_sub(1) * POINTS_PER_TIER;
        let tab_view = tree.tabs.get(tab);
        if tab_view.map_or(0, |v| v.points_spent) + tab_planned(plan, talents) < need {
            v.reqs.push(TalentReq::Tier {
                points: need,
                tab: tab_view.map(|v| v.name.clone()).unwrap_or_default(),
            });
        }
        v.reqs.extend(
            t.reqs
                .iter()
                .filter(|r| matches!(r, TalentReq::Spell { .. }))
                .cloned(),
        );
    }
    v
}

/// `SetTalent`'s preview build: the tooltip of the planned rank, `None` when the call is not one.
fn set_talent_preview(lua: &Lua, this: &Table, args: &[Value]) -> mlua::Result<Option<()>> {
    let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Nil);
    let (Some(tab), Some(index)) = (
        binding_abi::is_number(lua, arg(0)),
        binding_abi::is_number(lua, arg(1)),
    ) else {
        return Ok(None);
    };
    if !truthy(&arg(5)) || truthy(&arg(2)) || !is_player_group(lua, &arg(3), arg(4)) {
        return Ok(None);
    }
    if !refresh(lua) {
        return Ok(None);
    }
    let (Some(tab), Some(index)) = (index0(tab as i32), index0(index as i32)) else {
        return Ok(None);
    };
    let tree = tree(lua);
    let Some(t) = tree.talents.get(tab).and_then(|t| t.get(index)) else {
        return Ok(None);
    };
    let plan = planned(lua);
    let view = planned_view(&plan, &tree, tab, t);
    let hint = can_add(&plan, &tree, tab, index).then_some("TALENT_TOOLTIP_ADDPREVIEWPOINT");
    talent::render_talent(lua, this, &view, hint)?;
    Ok(Some(()))
}

fn namespace(lua: &Lua, name: &str) -> mlua::Result<Table> {
    let g = lua.globals();
    match g.get::<Value>(name)? {
        Value::Table(t) => Ok(t),
        _ => {
            let t = lua.create_table()?;
            g.set(name, t.clone())?;
            Ok(t)
        }
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Plan::default());
    super::set_before_walk(
        lua,
        "CHARACTER_POINTS_CHANGED",
        lua.create_function(|lua, ()| {
            refresh(lua);
            Ok(())
        })?,
    )?;
    let g = lua.globals();
    g.set("AddPreviewTalentPoints", lua.create_function(add_points)?)?;
    g.set("ResetPreviewTalentPoints", lua.create_function(reset_tab)?)?;
    g.set(
        "ResetGroupPreviewTalentPoints",
        lua.create_function(reset_group)?,
    )?;
    g.set(
        "GetPreviewTalentPointsSpent",
        lua.create_function(tab_spent)?,
    )?;
    g.set(
        "GetGroupPreviewTalentPointsSpent",
        lua.create_function(group_spent)?,
    )?;
    g.set("LearnPreviewTalents", lua.create_function(learn)?)?;
    let spec = namespace(lua, "C_SpecializationInfo")?;
    spec.set("GetTalentInfo", lua.create_function(info)?)?;
    spec.set("GetTalentPrereqs", lua.create_function(prereqs)?)?;

    let methods: Table = lua.named_registry_value(crate::script::tooltip::REG_TOOLTIP_METHODS)?;
    let stock: Function = methods.get("SetTalent")?;
    methods.set(
        "SetTalent",
        lua.create_function(move |lua, (this, rest): (Table, MultiValue)| {
            let args: Vec<Value> = rest.iter().cloned().collect();
            if set_talent_preview(lua, &this, &args)?.is_some() {
                return Ok(());
            }
            stock.call::<()>((this, rest))
        })?,
    )
}
