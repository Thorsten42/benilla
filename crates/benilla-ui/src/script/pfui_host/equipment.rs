//! Equipment operations select live item GUIDs and enter the existing atomic swap queue.
//!
//! Follows ClassicAPI's `equipmentset/Api.cpp`, `equipmentset/Action.cpp`.

use super::{Extras, Model};
use crate::script::{ContainerMove, ScriptValue, EQUIPMENT_BAG};
use mlua::{Lua, MultiValue, Table, Value};

pub(super) fn locked(lua: &Lua, model: &Model, bag: i64, slot: u32) -> bool {
    if bag == EQUIPMENT_BAG {
        crate::script::worn::worn_slot(lua, model, slot as usize)
            .as_ref()
            .is_some_and(|s| crate::script::cursor::item_locked(model, s.guid) || s.flags & 4 != 0)
    } else {
        crate::script::held::bag_slot(lua, model, bag, slot)
            .is_some_and(|s| crate::script::cursor::item_locked(model, s.guid) || s.flags & 4 != 0)
    }
}

fn location(bag: i64, slot: u32) -> Option<u32> {
    if slot == 0 || slot > 255 {
        return None;
    }
    Some(match bag {
        EQUIPMENT_BAG if slot <= 19 => 0x0010_0000 | slot,
        0..=4 => 0x0030_0000 | (bag as u32 * 256) | slot,
        // The main bank carries the inventory slot id (`INVSLOT_BANK1` 40 onward).
        -1 if slot <= 24 => 0x0040_0000 | (39 + slot),
        5..=10 => 0x0060_0000 | ((bag as u32 - 4) * 256) | slot,
        _ => return None,
    })
}

/// `SendSwapPacket` (`item/Swap.cpp`): a held item goes back to its slot first, then the engine's
/// `SwapItem` (`0x5e0c40`) sends the move, asks its bind question or waits for the record.
fn send_swap(lua: &Lua, mv: ContainerMove) {
    use crate::script::cursor::{clear_cursor, swap::swap_and_file, CursorPayload};
    crate::script::tick::verb(lua, |model| {
        if matches!(model.cursor, Some(CursorPayload::Item(_))) {
            clear_cursor(model);
        }
        swap_and_file(lua, model, mv);
    });
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let bridge = lua.create_table()?;
    bridge.set(
        "tooltips",
        lua.named_registry_value::<mlua::Table>(crate::script::tooltip::REG_TOOLTIP_METHODS)?,
    )?;
    // `GameTooltip:SetAnchorType(anchorType [, x [, y]])` (`tooltip/Layout.cpp`): the type must
    // pass `lua_isstring`; each offset its own `lua_isnumber`, else 0.
    bridge.set(
        "set_anchor_type",
        lua.create_function(|lua, (this, anchor, x, y): (Table, Value, Value, Value)| {
            let h = crate::script::object::frame_handle_of(lua, &this)?;
            let Some(name) = crate::script::binding_abi::optional_string(lua, &anchor) else {
                return Err(mlua::Error::runtime(
                    "Usage: GameTooltip:SetAnchorType( anchorType [,Xoffset] [,Yoffset] )",
                ));
            };
            let offset =
                |v| crate::script::binding_abi::is_number(lua, v).map_or(0.0, |n| n as f32);
            crate::script::tooltip::set_anchor_type(
                lua,
                h,
                crate::script::pfui_host::tooltip_layout::anchor_by_name(&name),
                offset(x),
                offset(y),
            );
            Ok(())
        })?,
    )?;
    bridge.set(
        "snapshot",
        lua.create_function(|lua, ()| {
            let extras = lua.app_data_ref::<Extras>().expect("items");
            let model = lua.app_data_ref::<Model>().expect("model");
            let snapshot = lua.create_table()?;
            for (&(bag, slot), item) in &extras.instances {
                let Some(code) = location(bag, slot) else {
                    continue;
                };
                if item.guid == 0 {
                    continue;
                }
                let row = lua.create_table()?;
                row.set("guid", format!("0x{:016X}", item.guid))?;
                row.set("itemID", item.item_id)?;
                row.set(
                    "name",
                    item.name.as_deref().or_else(|| {
                        model
                            .item_templates
                            .get(&item.item_id)
                            .map(|item| item.name.as_str())
                    }),
                )?;
                row.set("bag", bag)?;
                row.set("slot", slot)?;
                row.set("location", code)?;
                row.set("locked", locked(lua, &model, bag, slot))?;
                snapshot.push(row)?;
            }
            Ok(snapshot)
        })?,
    )?;
    // `Item::Swap::FromBag`, `FromPaperdoll` and `ToBag` (`item/Swap.cpp`): one whole-stack swap
    // with a doll slot, no lock or fit test of its own; the server's refusal comes back through
    // `refused`. A bank position needs the bank open.
    bridge.set(
        "move",
        lua.create_function(
            |lua, (src_bag, src_slot, dst_bag, dst_slot): (i64, u32, i64, u32)| {
                let to_paperdoll = dst_bag == EQUIPMENT_BAG && (1..=19).contains(&dst_slot);
                let to_bag = (0..=4).contains(&dst_bag) && dst_slot > 0;
                if !(to_paperdoll || to_bag)
                    || !super::bag_position_available(lua, src_bag, src_slot)
                {
                    return Ok(false);
                }
                let held = lua
                    .app_data_ref::<Extras>()
                    .expect("items")
                    .instances
                    .get(&(src_bag, src_slot))
                    .is_some_and(|item| item.guid != 0);
                if !held || location(src_bag, src_slot).is_none() {
                    return Ok(false);
                }
                send_swap(
                    lua,
                    ContainerMove {
                        src_bag,
                        src_slot,
                        dst_bag,
                        dst_slot,
                        count: None,
                    },
                );
                Ok(true)
            },
        )?,
    )?;
    // `Tooltip::SetEvents::FireEquipmentSet`: the tooltip's OnTooltipSetEquipmentSet, no arguments.
    bridge.set(
        "fire_equipment_set",
        lua.create_function(|lua, this: Table| {
            let h = crate::script::object::frame_handle_of(lua, &this)?;
            super::super::tooltip_subjects::fire_set(
                lua,
                h,
                "OnTooltipSetEquipmentSet",
                Vec::new(),
            );
            Ok(())
        })?,
    )?;
    // `Item::Location::BankerOpen`.
    bridge.set(
        "bank_open",
        lua.create_function(|lua, ()| {
            Ok(lua
                .app_data_ref::<Model>()
                .is_some_and(|model| model.bank.is_some()))
        })?,
    )?;
    // The `SMSG_SET_PROFICIENCY` subclass mask of an item class (`VAR_PROFICIENCY_TABLE`), nil
    // for a class no packet named.
    bridge.set(
        "proficiency",
        lua.create_function(|lua, class: u32| {
            Ok(crate::script::live::ask(lua, &crate::script::ProficiencyQuery(class)).flatten())
        })?,
    )?;
    // The item guids of the inventory refusals since the last call (`Pending::OnPacket`).
    bridge.set(
        "refused",
        lua.create_function(|lua, ()| {
            let guids = super::take_refusals(lua);
            lua.create_sequence_from(guids.into_iter().map(|guid| format!("0x{guid:016X}")))
        })?,
    )?;
    bridge.set(
        "event",
        lua.create_function(|lua, args: MultiValue| {
            let mut args = args.into_iter();
            let Some(Value::String(event)) = args.next() else {
                return Err(mlua::Error::runtime("equipment event requires a name"));
            };
            let mut payload = Vec::new();
            for value in args {
                payload.push(match value {
                    Value::Integer(value) => ScriptValue::Int(value),
                    Value::Number(value) => ScriptValue::Number(value),
                    Value::String(value) => ScriptValue::Str(value.to_string_lossy()),
                    Value::Boolean(value) => ScriptValue::Bool(value),
                    Value::Nil => ScriptValue::Nil,
                    _ => return Err(mlua::Error::runtime("invalid equipment event payload")),
                });
            }
            crate::script::pfui_host::fire_pfui_event(lua, &event.to_string_lossy(), payload);
            Ok(())
        })?,
    )?;
    super::super::equipment_actions::install(lua, &bridge)?;
    lua.set_named_registry_value("benilla.pfui.equipment_bridge", bridge)
}
