//! Equipment sets use a local cursor tag and character bindings, never a server action type.
//!
//! Follows ClassicAPI's `equipmentset/Action.cpp`, `cursor/Changed.cpp`.

use crate::script::{
    cursor::{self, CursorAction, CursorPayload},
    Model, ScriptValue,
};
use mlua::{Lua, Table};

// Reserved only inside the shared cursor. The stock PlaceAction packer explicitly refuses it.
const SET_CURSOR: u8 = 0xfe;

impl CursorAction {
    /// Whether the payload is an equipment set, which no server action type names.
    pub fn is_equipment_set(&self) -> bool {
        self.kind == SET_CURSOR
    }
}

pub(crate) fn held_set(model: &Model) -> Option<u32> {
    match &model.cursor {
        Some(CursorPayload::Action(action)) if action.is_equipment_set() => Some(action.action),
        _ => None,
    }
}

/// The cursor as of the last `CURSOR_CHANGED`: the payload, ClassicAPI's raw compare
/// (`Info::ReadRaw`), and the reported type and ID the next event names as the old ones.
#[derive(Clone, Default)]
pub(crate) struct CursorState {
    payload: Option<CursorPayload>,
    kind: i64,
    id: u32,
}

/// `Cursor::Info::Current`: the `Enum.UICursorType` and the identifying number of what the
/// cursor holds; a pet action's number is 0.
fn cursor_state(model: &Model) -> CursorState {
    let (kind, id) = match &model.cursor {
        None => (0, 0),
        Some(CursorPayload::Item(item)) => (1, item.item_id),
        Some(CursorPayload::Ammo(ammo)) => (1, ammo.item_id),
        Some(CursorPayload::Money(money)) => (2, money.copper),
        Some(CursorPayload::Spell(spell)) => (3, spell.spell_id),
        Some(CursorPayload::PetAction(_)) => (4, 0),
        Some(CursorPayload::Merchant(item)) => (5, item.row + 1),
        Some(CursorPayload::Macro(macro_)) => (7, macro_.id),
        Some(CursorPayload::StablePet(pet)) => (9, u32::from(pet.slot)),
        Some(CursorPayload::Action(action)) => (
            match action.kind & 0xf0 {
                0x00 => 3,
                0x40 => 7,
                0x80 => 1,
                _ if action.is_equipment_set() => 12,
                _ => 0,
            },
            action.action,
        ),
    };
    CursorState {
        payload: model.cursor.clone(),
        kind,
        id,
    }
}

/// ClassicAPI's `CURSOR_CHANGED` (`cursor/Changed.cpp`): a once-per-world-tick diff of the
/// cursor, so it follows the stock `CURSOR_UPDATE` and a change undone within one frame raises
/// nothing. `isDefault, newType, oldType, oldID`.
pub(crate) fn cursor_tick(lua: &Lua) {
    let (next, previous) = {
        let mut model = lua.app_data_mut::<Model>().expect("model");
        let Some(previous) = model.pfui_cursor.as_ref() else {
            return;
        };
        if previous.payload == model.cursor {
            return;
        }
        let next = cursor_state(&model);
        let previous = model.pfui_cursor.replace(next.clone()).unwrap_or_default();
        (next, previous)
    };
    super::fire_pfui_event(
        lua,
        "CURSOR_CHANGED",
        vec![
            if next.kind == 0 {
                ScriptValue::Int(1)
            } else {
                ScriptValue::Nil
            },
            ScriptValue::Int(next.kind),
            ScriptValue::Int(previous.kind),
            ScriptValue::Int(i64::from(previous.id)),
        ],
    );
}

pub(super) fn install(lua: &Lua, bridge: &Table) -> mlua::Result<()> {
    {
        let mut model = lua.app_data_mut::<Model>().expect("model");
        model.pfui_cursor = Some(cursor_state(&model));
    }
    bridge.set(
        "heldSet",
        lua.create_function(|lua, ()| Ok(held_set(&lua.app_data_ref::<Model>().expect("model"))))?,
    )?;
    bridge.set(
        "hasCursor",
        lua.create_function(|lua, ()| {
            Ok(lua.app_data_ref::<Model>().expect("model").cursor.is_some())
        })?,
    )?;
    // `EngineWouldPlace`: a held spell, bag item, macro or bar action, which the engine's pickup
    // and use place; anything else on the cursor they ignore.
    bridge.set(
        "wouldPlace",
        lua.create_function(|lua, ()| {
            Ok(lua
                .app_data_ref::<Model>()
                .expect("model")
                .cursor
                .as_ref()
                .is_some_and(crate::script::action::places_held))
        })?,
    )?;
    bridge.set("flag", super::frame_extras::flag_reader(lua)?)?;
    bridge.set(
        "hasServerAction",
        lua.create_function(|lua, slot: u32| {
            Ok(lua
                .app_data_ref::<Model>()
                .expect("model")
                .actions
                .get(&slot)
                .is_some_and(|action| action.action != 0))
        })?,
    )?;
    bridge.set(
        "setCursor",
        lua.create_function(|lua, (id, texture): (Option<u32>, Option<String>)| {
            // Through the engine's own setter, so the clear and the set each fire their events
            // inside this call, as any cursor verb's do.
            match id {
                Some(id) => {
                    cursor::set_cursor(lua, true, cursor::Setter::Free, move |_| {
                        Some(CursorPayload::Action(CursorAction {
                            src_slot: 0,
                            kind: SET_CURSOR,
                            action: id,
                            texture,
                            count: 0,
                            consumable: false,
                            state: None,
                        }))
                    });
                }
                None => crate::script::tick::verb(lua, cursor::clear_cursor),
            }
            Ok(())
        })?,
    )?;
    Ok(())
}
