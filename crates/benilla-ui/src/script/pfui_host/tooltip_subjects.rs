//! Item subjects follow the stock builders and clear/hide lifecycle, outside stock widget state.
//!
//! The game object a tooltip shows is the one the world hover's builder kept (`+0x370`):
//! `GameTooltip:HasGameObject()` and `GetGameObject()` → name (empty until the record is known),
//! template id, GUID string; nothing once the object left the view.
//!
//! `GameTooltip:IsEquippedItem()` answers whether the item shown is in an equipped slot.
//!
//! Each builder's end runs the tooltip's script of it ([`fire_set`]): `OnTooltipSetItem` with the
//! GUID of the item object drawn, `OnTooltipSetSpell`, `OnTooltipSetUnit` and
//! `OnTooltipSetGameObject`, whoever asked for the build: a setter, the world's hover, a refresh
//! of the unit shown or an item record's arrival.
//!
//! Follows ClassicAPI's `item/Tooltip.cpp`, `unit/Tooltip.cpp`, `spell/Tooltip.cpp`,
//! `gameobject/Tooltip.cpp`, `tooltip/CompareItem.cpp`, `tooltip/SetEvents.cpp`,
//! `equipmentset/Tooltip.cpp`.

use crate::script::{object::frame_handle_of, tooltip::REG_TOOLTIP_METHODS, Model};
use crate::widget::{FrameHandle, KindState};
use mlua::{Function, Lua, MultiValue, Table, Value};
use std::collections::HashMap;

/// The item a tooltip shows. An instance (a setter whose engine path stores the item's GUID)
/// carries its dressed name and link; a link or row path stores the ID alone, and `GetItem`
/// builds the basic link from the cached record (`item/Tooltip.cpp`).
#[derive(Clone)]
struct Item {
    id: u32,
    name: Option<String>,
    link: Option<String>,
}

/// The setters whose item is a live object, whose GUID the engine stores on the tooltip.
const INSTANCE_SETTERS: &[&str] = &[
    "SetBagItem",
    "SetInventoryItem",
    "SetBuybackItem",
    "SetSendMailItem",
    "SetTradePlayerItem",
    "SetAuctionSellItem",
];

#[derive(Default)]
struct Subjects {
    items: HashMap<FrameHandle, Item>,
    spells: HashMap<FrameHandle, u32>,
    pending: Vec<(FrameHandle, Option<Item>)>,
    epoch: u64,
    /// A tooltip script is running (`g_firing`), or the worn item of a comparison is being drawn
    /// (`g_suppress`): a build then runs no script.
    quiet: bool,
}

pub(crate) fn clear(lua: &Lua, handle: FrameHandle) -> u64 {
    let Some(mut subjects) = lua.app_data_mut::<Subjects>() else {
        return 0;
    };
    subjects.items.remove(&handle);
    subjects.spells.remove(&handle);
    subjects.epoch = subjects.epoch.wrapping_add(1);
    subjects.epoch
}

/// Spell builders publish after their cleared callbacks, before showing the actual lines.
pub(crate) fn set_spell(lua: &Lua, handle: FrameHandle, id: u32) {
    if let Some(mut subjects) = lua.app_data_mut::<Subjects>() {
        subjects.items.remove(&handle);
        if id == 0 {
            subjects.spells.remove(&handle);
        } else {
            subjects.spells.insert(handle, id);
        }
    }
}

/// Restore the builder's subject after cleared callbacks, before its OnShow. A nested builder
/// supersedes its caller. A failed/empty builder hides and HasItem remains false.
pub(crate) fn resume(lua: &Lua, handle: FrameHandle, epoch: u64) {
    let Some(mut subjects) = lua.app_data_mut::<Subjects>() else {
        return;
    };
    if subjects.epoch != epoch {
        return;
    }
    let item = subjects
        .pending
        .last()
        .filter(|(h, _)| *h == handle)
        .and_then(|(_, item)| item.clone());
    if let Some(item) = item {
        subjects.items.insert(handle, item);
    }
}

/// The item builder's end (`BuildItem_h`): the line of the equipment sets that saved the item
/// object `guid`, then `OnTooltipSetItem` with that GUID, nil for a row or a link, which has none.
pub(crate) fn item_built(
    lua: &Lua,
    this: &Table,
    handle: FrameHandle,
    guid: Option<u64>,
) -> mlua::Result<()> {
    if lua.app_data_ref::<Subjects>().is_none() {
        return Ok(());
    }
    let guid = match guid.filter(|guid| *guid != 0) {
        Some(guid) => Value::String(lua.create_string(format!("0x{guid:016X}"))?),
        None => Value::Nil,
    };
    // A build that waits for its record drew nothing; its rebuild comes back through here.
    if !guid.is_nil() && has_lines(lua, handle) {
        set_line(lua, this, guid.clone())?;
    }
    fire_set(lua, handle, "OnTooltipSetItem", vec![guid]);
    Ok(())
}

/// ClassicAPI's line after an item build (`equipmentset/Tooltip.cpp`'s `AfterItemBuild`): the
/// equipment sets that saved the item, in white after `EQUIPMENT_SETS`, unless
/// `dontShowEquipmentSetsOnItems`.
fn set_line(lua: &Lua, this: &Table, guid: Value) -> mlua::Result<()> {
    let hidden = crate::script::cvars::cvar_text(lua, "dontShowEquipmentSetsOnItems")
        .is_some_and(|v| v.trim().parse::<f64>().unwrap_or(0.0) != 0.0);
    if hidden {
        return Ok(());
    }
    let Ok(bridge) = lua.named_registry_value::<Table>("benilla.pfui.equipment_bridge") else {
        return Ok(());
    };
    let Ok(list) = bridge.get::<Function>("setListFor") else {
        return Ok(());
    };
    let Some(list) = list.call::<Option<String>>(guid)? else {
        return Ok(());
    };
    let format = lua
        .globals()
        .get::<Option<String>>("EQUIPMENT_SETS")?
        .unwrap_or_else(|| "Equipment Sets: |cFFFFFFFF%s|r".to_owned());
    let line = format.replacen("%s", &list, 1);
    this.get::<Function>("AddLine")?
        .call::<()>((this.clone(), line, 1.0, 0.82, 0.0, true))
}

fn has_lines(lua: &Lua, handle: FrameHandle) -> bool {
    let model = lua.app_data_ref::<Model>().expect("model");
    matches!(model.arena.frame(handle).map(|f| &f.kind_state), Some(KindState::Tooltip(t)) if t.num_lines > 0)
}

fn shown_item(lua: &Lua, handle: FrameHandle) -> Option<Item> {
    if !has_lines(lua, handle) {
        return None;
    }
    lua.app_data_ref::<Subjects>()
        .and_then(|s| s.items.get(&handle).cloned())
}

/// The entry of the item the tooltip `handle` shows, with the random suffix of an item object:
/// `None` in its place for a link or a row, which stores the entry alone.
pub(crate) fn shown_entry(lua: &Lua, handle: FrameHandle) -> Option<(u32, Option<i32>)> {
    let item = shown_item(lua, handle)?;
    let suffix = item.link.as_deref().map(super::items::link_suffix);
    Some((item.id, suffix))
}

fn number(args: &MultiValue, index: usize) -> Option<usize> {
    match args.get(index)? {
        Value::Integer(n) => usize::try_from(*n).ok(),
        Value::Number(n) if n.is_finite() && *n >= 0.0 => Some(*n as usize),
        _ => None,
    }
}

fn text(args: &MultiValue, index: usize) -> Option<String> {
    match args.get(index)? {
        Value::String(s) => Some(s.to_string_lossy()),
        _ => None,
    }
}

fn subject(lua: &Lua, verb: &str, args: &MultiValue) -> mlua::Result<Option<Item>> {
    let getter = match verb {
        "SetBagItem" => Some("GetContainerItemLink"),
        "SetInventoryItem" => Some("GetInventoryItemLink"),
        "SetQuestItem" => Some("GetQuestItemLink"),
        "SetQuestLogItem" => Some("GetQuestLogItemLink"),
        "SetTradePlayerItem" => Some("GetTradePlayerItemLink"),
        "SetTradeTargetItem" => Some("GetTradeTargetItemLink"),
        "SetLootItem" => Some("GetLootSlotLink"),
        "SetLootRollItem" => Some("GetLootRollItemLink"),
        "SetMerchantItem" => Some("GetMerchantItemLink"),
        "SetAuctionItem" => Some("GetAuctionItemLink"),
        _ => None,
    };
    let link: Option<String> = if verb == "SetHyperlink" {
        text(args, 1)
    } else if let Some(getter) = getter {
        let getter: Function = lua.globals().get(getter)?;
        // These link getters take at most two arguments; extra builder flags stay private.
        getter.call(MultiValue::from_vec(
            args.iter().skip(1).take(2).cloned().collect(),
        ))?
    } else {
        None
    };
    let id_from_link = link.as_deref().and_then(|link| {
        let raw = link
            .strip_prefix("item:")
            .or_else(|| link.split_once("|Hitem:").map(|(_, tail)| tail))?;
        raw.split([':', '|']).next()?.parse::<u32>().ok()
    });
    let model = lua.app_data_ref::<Model>().expect("model");
    let index = number(args, 1);
    let row = index.and_then(|i| i.checked_sub(1));
    let fallback = match verb {
        "SetBagItem" => {
            let bag = args
                .get(1)
                .cloned()
                .and_then(|v| lua.coerce_integer(v).ok().flatten());
            bag.zip(number(args, 2).and_then(|i| u32::try_from(i).ok()))
                .and_then(|(bag, slot)| crate::script::held::bag_slot(lua, &model, bag, slot))
                .map(|s| s.item_id)
        }
        "SetInventoryItem" => text(args, 1)
            .and_then(|unit| number(args, 2).and_then(|i| super::inv_slot(lua, &model, &unit, i)))
            .map(|s| s.item_id),
        "SetQuestItem" => {
            let panel = crate::script::quest::state(lua);
            panel
                .as_ref()
                .and_then(|q| {
                    text(args, 1).and_then(|kind| crate::script::quest::item_vec(q, &kind))
                })
                .and_then(|items| {
                    number(args, 2)
                        .and_then(|i| i.checked_sub(1))
                        .and_then(|i| items.get(i))
                })
                .map(|item| item.item_id)
        }
        // The selected quest's record lists its `(item id, count)` pairs.
        "SetQuestLogItem" => model
            .selected_quest_record()
            .and_then(|q| match text(args, 1).as_deref() {
                Some("choice") => Some(&q.choices),
                Some("reward") => Some(&q.rewards),
                _ => None,
            })
            .and_then(|items| {
                number(args, 2)
                    .and_then(|i| i.checked_sub(1))
                    .and_then(|i| items.get(i))
            })
            .map(|&(item_id, _)| item_id),
        "SetMerchantItem" => row
            .and_then(|i| crate::script::merchant::row(lua, &model, i))
            .map(|s| s.item_id),
        "SetBuybackItem" => row
            .and_then(|i| crate::script::merchant::buyback_row(lua, &model, i))
            .map(|s| s.item_id),
        "SetLootItem" => index
            .and_then(|slot| crate::script::loot::slot_now(lua, &model, slot))
            .flatten()
            .filter(|r| !r.is_coin)
            .map(|r| r.item_id),
        "SetLootRollItem" => index
            .and_then(|id| u32::try_from(id).ok())
            .and_then(|id| crate::script::loot_roll::entry(lua, id))
            .map(|r| r.item_id),
        "SetTradePlayerItem" | "SetTradeTargetItem" => index
            .and_then(|i| {
                crate::script::trade::slot_now(lua, &model, i, verb == "SetTradePlayerItem")
            })
            .map(|i| i.item_id),
        "SetInboxItem" => index
            .and_then(|i| crate::script::mail::row_now(lua, &model, i))
            .map(|m| m.item_id),
        "SetAuctionItem" => model
            .auction
            .as_ref()
            .and_then(|a| {
                text(args, 1)
                    .and_then(|kind| crate::script::auction::list_index_of(&kind))
                    .map(|i| &a.lists[i])
            })
            .and_then(|list| {
                number(args, 2)
                    .and_then(|i| i.checked_sub(1))
                    .and_then(|i| list.rows.get(i))
            })
            .map(|item| item.item_id),
        "SetAuctionSellItem" => model.auction_sell_item.as_ref().map(|i| i.item_id),
        "SetSendMailItem" => model.mail_send_item.as_ref().map(|i| i.item_id),
        "SetAction" => index
            .and_then(|i| u32::try_from(i).ok())
            .and_then(|i| model.actions.get(&i))
            .filter(|a| a.kind == 0x80)
            .map(|a| a.action),
        "SetTradeSkillItem" => index
            .and_then(|i| crate::script::tradeskill::recipe_at(&model, i))
            .and_then(|recipe| match number(args, 2) {
                Some(i) => i
                    .checked_sub(1)
                    .and_then(|i| recipe.reagents.get(i))
                    .map(|r| r.item),
                None => Some(recipe.product_item),
            }),
        "SetCraftItem" => model
            .craft
            .as_ref()
            .and_then(|c| row.and_then(|i| c.recipes.get(i)))
            .and_then(|r| {
                number(args, 2)
                    .and_then(|i| i.checked_sub(1))
                    .and_then(|i| r.reagents.get(i))
            })
            .map(|r| r.item),
        "SetTrainerService" => index
            .and_then(|i| crate::script::trainer::service(&model, i))
            .and_then(|service| match service.tooltip {
                crate::script::trainer::TrainerTooltip::Item(id) => Some(id),
                _ => None,
            }),
        "SetCraftSpell" => model
            .craft
            .as_ref()
            .and_then(|c| row.and_then(|i| c.recipes.get(i)))
            .and_then(|recipe| match recipe.tooltip {
                crate::script::craft::CraftTooltip::Item(id) => Some(id),
                _ => None,
            }),
        _ => None,
    };
    let Some(id) = id_from_link.or(fallback).filter(|id| *id != 0) else {
        return Ok(None);
    };
    if !INSTANCE_SETTERS.contains(&verb) {
        return Ok(Some(Item {
            id,
            name: None,
            link: None,
        }));
    }
    let view = model.item_templates.get(&id);
    let name = link
        .as_deref()
        .and_then(|link| {
            link.split_once("|h[")?
                .1
                .split_once("]|h")
                .map(|(name, _)| name.to_owned())
        })
        .or_else(|| view.map(|view| view.name.clone()));
    // Instance links retain enchant/suffix/unique fields. Bare-ID sources use the cached
    // template's name; no cold item name is invented.
    let link = link.or_else(|| {
        view.map(|view| {
            format!(
                "|c{}|Hitem:{id}:0:0:0|h[{}]|h|r",
                super::items::quality_color(view.quality),
                view.name
            )
        })
    });
    Ok(Some(Item { id, name, link }))
}

/// Run one of ClassicAPI's tooltip scripts on `handle` (`FireScript`), its error recorded. A build
/// a script makes runs none, and neither does one inside [`quietly`]; a stock client has none.
pub(crate) fn fire_set(lua: &Lua, handle: FrameHandle, script: &str, args: Vec<Value>) {
    match lua.app_data_mut::<Subjects>() {
        Some(mut subjects) if !subjects.quiet => subjects.quiet = true,
        _ => return,
    }
    let id = lua.app_data_mut::<Model>().expect("model").frame_id(handle);
    if let Err(e) = crate::script::event::fire_widget_handler(lua, id, script, args) {
        lua.app_data_mut::<Model>()
            .expect("model")
            .record_lua_error(&e);
    }
    set_quiet(lua, false);
}

fn set_quiet(lua: &Lua, quiet: bool) -> bool {
    lua.app_data_mut::<Subjects>()
        .map_or(quiet, |mut s| std::mem::replace(&mut s.quiet, quiet))
}

/// Run `build` without the tooltip scripts (`Suppressor`): the worn item under a comparison's
/// header is not the item the player pointed at.
pub(crate) fn quietly<T>(lua: &Lua, build: impl FnOnce() -> T) -> T {
    let before = set_quiet(lua, true);
    let built = build();
    set_quiet(lua, before);
    built
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Subjects::default());
    let methods: Table = lua.named_registry_value(REG_TOOLTIP_METHODS)?;
    let original: Function = methods.get("SetUnit")?;
    methods.set(
        "SetUnit",
        lua.create_function(move |lua, args: MultiValue| super::units::call(lua, &original, args))?,
    )?;
    for verb in [
        "SetBagItem",
        "SetInventoryItem",
        "SetHyperlink",
        "SetQuestItem",
        "SetQuestLogItem",
        "SetTradePlayerItem",
        "SetTradeTargetItem",
        "SetLootItem",
        "SetLootRollItem",
        "SetMerchantItem",
        "SetBuybackItem",
        "SetInboxItem",
        "SetAuctionItem",
        "SetAuctionSellItem",
        "SetSendMailItem",
        "SetAction",
        "SetTradeSkillItem",
        "SetCraftItem",
        "SetTrainerService",
        "SetCraftSpell",
    ] {
        let original: Function = methods.get(verb)?;
        methods.set(
            verb,
            lua.create_function(move |lua, args: MultiValue| {
                let this: Table =
                    mlua::FromLua::from_lua(args.front().cloned().unwrap_or(Value::Nil), lua)?;
                // A ClassicAPI client opens a profession link in its window instead of drawing it.
                if verb == "SetHyperlink" {
                    if let Some(link) = text(&args, 1).filter(|link| link.starts_with("trade:")) {
                        super::professions::open_link(lua, &link)?;
                        this.get::<Function>("Hide")?.call::<()>(this.clone())?;
                        return Ok(MultiValue::new());
                    }
                }
                let handle = frame_handle_of(lua, &this)?;
                let item = subject(lua, verb, &args)?;
                lua.app_data_mut::<Subjects>()
                    .expect("subjects")
                    .pending
                    .push((handle, item));
                let result = original.call::<MultiValue>(args);
                lua.app_data_mut::<Subjects>()
                    .expect("subjects")
                    .pending
                    .pop();
                result
            })?,
        )?;
    }
    for name in ["HasItem", "GetItem"] {
        methods.set(
            name,
            lua.create_function(move |lua, this: Table| {
                let item = shown_item(lua, frame_handle_of(lua, &this)?);
                if name == "HasItem" {
                    return Ok(MultiValue::from_vec(vec![Value::Boolean(item.is_some())]));
                }
                let Some(mut item) = item else {
                    return Ok(MultiValue::new());
                };
                // The no-GUID path: the basic link from the cached record, nothing (and the
                // record asked for) while it is not cached.
                if item.link.is_none() {
                    let Some(view) = super::items::record_or_request(lua, item.id) else {
                        return Ok(MultiValue::new());
                    };
                    item.link = Some(format!(
                        "|c{}|Hitem:{}:0:0:0|h[{}]|h|r",
                        super::items::quality_color(view.quality),
                        item.id,
                        view.name
                    ));
                    item.name = Some(view.name);
                }
                let value = |s: Option<String>| {
                    s.map(|s| lua.create_string(s).map(Value::String))
                        .unwrap_or(Ok(Value::Nil))
                };
                Ok(MultiValue::from_vec(vec![
                    value(item.name)?,
                    value(item.link)?,
                    Value::Integer(i64::from(item.id)),
                ]))
            })?,
        )?;
    }
    // `IsEquippedItem()` (`tooltip/CompareItem.cpp`): whether an equipped slot (1-19) holds the
    // item the tooltip shows; false for any other subject.
    methods.set(
        "IsEquippedItem",
        lua.create_function(|lua, this: Value| {
            let Value::Table(this) = this else {
                return Err(mlua::Error::runtime("Usage: GameTooltip:IsEquippedItem()"));
            };
            let Some(item) = shown_item(lua, frame_handle_of(lua, &this)?).filter(|i| i.id > 0)
            else {
                return Ok(false);
            };
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok((1..=19).any(|slot| {
                crate::script::worn::worn_slot(lua, &model, slot)
                    .is_some_and(|worn| worn.item_id == item.id)
            }))
        })?,
    )?;
    for name in ["HasSpell", "GetSpell"] {
        methods.set(
            name,
            lua.create_function(move |lua, this: Table| {
                let handle = frame_handle_of(lua, &this)?;
                let model = lua.app_data_ref::<Model>().expect("model");
                let has_lines = matches!(model.arena.frame(handle).map(|f| &f.kind_state),
                    Some(KindState::Tooltip(t)) if t.num_lines > 0);
                let id = lua
                    .app_data_ref::<Subjects>()
                    .and_then(|s| s.spells.get(&handle).copied())
                    .filter(|_| has_lines);
                if name == "HasSpell" {
                    return Ok(MultiValue::from_vec(vec![Value::Boolean(id.is_some())]));
                }
                let Some(id) = id else {
                    return Ok(MultiValue::new());
                };
                let view = model
                    .spell_tooltips
                    .get(&id)
                    .or_else(|| model.pet_spell_tooltips.get(&id));
                let fallback = view.map(|view| (view.name.clone(), view.rank.clone()));
                drop(model);
                let metadata: Option<Table> = lua.globals().get("C_Spell")?;
                let info = metadata
                    .and_then(|api| api.get::<Option<Function>>("GetSpellInfo").ok().flatten())
                    .map(|get| get.call::<Option<Table>>(id))
                    .transpose()?
                    .flatten();
                let (spell_name, rank) = if let Some(info) = info {
                    (
                        info.get::<String>("name")?,
                        info.get::<Option<String>>("rank")?.unwrap_or_default(),
                    )
                } else if let Some((name, rank)) = fallback {
                    (name, rank.unwrap_or_default())
                } else {
                    return Ok(MultiValue::new());
                };
                Ok(MultiValue::from_vec(vec![
                    Value::String(lua.create_string(spell_name)?),
                    Value::String(lua.create_string(rank)?),
                    Value::Integer(i64::from(id)),
                ]))
            })?,
        )?;
    }
    for name in ["HasGameObject", "GetGameObject"] {
        methods.set(
            name,
            lua.create_function(move |lua, this: Value| {
                let Value::Table(this) = this else {
                    return Err(mlua::Error::runtime(format!("Usage: GameTooltip:{name}()")));
                };
                let handle = frame_handle_of(lua, &this)?;
                let guid = {
                    let model = lua.app_data_ref::<Model>().expect("model");
                    match model.arena.frame(handle).map(|f| &f.kind_state) {
                        Some(KindState::Tooltip(t)) => t.object_guid.filter(|g| *g != 0),
                        _ => None,
                    }
                };
                if name == "HasGameObject" {
                    return Ok(MultiValue::from_vec(vec![Value::Boolean(guid.is_some())]));
                }
                let Some(guid) = guid else {
                    return Ok(MultiValue::new());
                };
                let Some(plate) =
                    crate::script::live::ask(lua, &crate::script::ObjectPlateQuery(guid)).flatten()
                else {
                    return Ok(MultiValue::new());
                };
                Ok(MultiValue::from_vec(vec![
                    Value::String(lua.create_string(plate.name)?),
                    Value::Integer(((guid >> 24) & 0xff_ffff) as i64),
                    Value::String(lua.create_string(format!("0x{guid:016X}"))?),
                ]))
            })?,
        )?;
    }
    for name in ["HasUnit", "GetUnitGUID"] {
        methods.set(
            name,
            lua.create_function(move |lua, this: Table| {
                let handle = frame_handle_of(lua, &this)?;
                let model = lua.app_data_ref::<Model>().expect("model");
                let tooltip = match model.arena.frame(handle).map(|f| &f.kind_state) {
                    Some(KindState::Tooltip(t)) => Some(t),
                    _ => None,
                };
                let guid = tooltip.and_then(|t| t.unit_guid).filter(|guid| *guid != 0);
                if name == "HasUnit" {
                    return Ok(MultiValue::from_vec(vec![Value::Boolean(guid.is_some())]));
                }
                let Some(guid) = guid else {
                    return Ok(MultiValue::new());
                };
                drop(model);
                // `ResolveUnitName`: the name `UnitName` gives for the GUID, never the header
                // line an addon may have rewritten.
                let guid = lua.create_string(format!("0x{guid:016X}"))?;
                let name = lua
                    .globals()
                    .get::<Function>("UnitName")?
                    .call::<Value>(guid.clone())?;
                Ok(MultiValue::from_vec(vec![name, Value::String(guid)]))
            })?,
        )?;
    }
    // GameTooltip:GetUnit() → name, token: the unit shown and the token it was shown under (nil
    // when the token no longer binds the unit shown); nothing when no unit is shown.
    methods.set(
        "GetUnit",
        lua.create_function(|lua, this: Value| {
            let Value::Table(this) = this else {
                return Err(mlua::Error::runtime("Usage: GameTooltip:GetUnit()"));
            };
            let handle = frame_handle_of(lua, &this)?;
            let (guid, token) = {
                let model = lua.app_data_ref::<Model>().expect("model");
                match model.arena.frame(handle).map(|f| &f.kind_state) {
                    Some(KindState::Tooltip(t)) => (t.unit_guid.unwrap_or(0), t.unit_token.clone()),
                    _ => (0, None),
                }
            };
            if guid == 0 {
                return Ok(MultiValue::new());
            }
            let name = lua
                .globals()
                .get::<Function>("UnitName")?
                .call::<Value>(format!("0x{guid:016X}"))?;
            let token = match token {
                Some(token) => Value::String(lua.create_string(token)?),
                None => Value::Nil,
            };
            Ok(MultiValue::from_vec(vec![name, token]))
        })?,
    )?;
    // GameTooltip:IsUnit(unit) → 1 when the token names the unit shown, by guid; else nil.
    methods.set(
        "IsUnit",
        lua.create_function(|lua, (this, token): (Table, Value)| {
            let handle = frame_handle_of(lua, &this)?;
            let token = match &token {
                Value::String(t) => t.to_string_lossy(),
                Value::Integer(n) => n.to_string(),
                Value::Number(n) => n.to_string(),
                _ => return Err(mlua::Error::runtime("Usage: GameTooltip:IsUnit(\"unit\")")),
            };
            let guid = super::auras::unit_guid(lua, &token).unwrap_or(0);
            let model = lua.app_data_ref::<Model>().expect("model");
            let shown = match model.arena.frame(handle).map(|f| &f.kind_state) {
                Some(KindState::Tooltip(t)) => t.unit_guid.unwrap_or(0),
                _ => 0,
            };
            Ok((guid != 0 && guid == shown).then_some(1))
        })?,
    )?;
    Ok(())
}
