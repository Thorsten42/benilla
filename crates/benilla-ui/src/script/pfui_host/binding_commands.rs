//! The key binding commands 4.3.4 runs itself, `SPELL x`, `ITEM x`, `MACRO x` and `CLICK f:b`
//! (`CGUIBindings::ExecKey`), on 1.12's own pieces, for a key only: a press dispatched to one of
//! them runs it here instead of looking it up in the command table, and `RunBinding` reaches the
//! table, which has none of them.
//!
//! - `SPELL x`, on release: the spell the books name `x` (highest rank without one), cast at the
//!   player when SELFCAST is held, at the focus when FOCUSCAST is, else with no explicit target.
//! - `ITEM x`, on release: the item named `x` the player carries, worn first, then bags 0-4, used
//!   with that target.
//! - `MACRO x`, on release: macro index `x` when it is all digits, else the macro named `x`, run
//!   with the button "LeftButton".
//! - `CLICK f:b`, on press and release: the frame `GetClickFrame` names `f` (never the world frame)
//!   gets a virtual mouse down and up for button `b`: its `OnMouseDown`/`OnMouseUp` script with the
//!   name, then for a Button the click state machine with no hit test, clicking for any press
//!   (down) or release (up) registration.
//!
//! While one runs, the modifiers of the key it is bound to are not held (`KeyStateOverride`): on
//! `SHIFT-1` a click's handler finds `IsShiftKeyDown()` nil, and ALT held beside it still self-casts.
//! The dispatch keeps those modifiers with the command ([`keyed`]). A command of the table sees the
//! live keys, as in 1.12.
//!
//! Follows ClassicAPI's `bindings/Command.cpp` and the key dispatch of `bindings/Api.cpp`.

use mlua::{Function, Lua, Table, Value};

use super::attributes::{ClickAction, Finish};
use super::{modified_clicks, modifier_keys};
use crate::script::object::frame_handle_of;
use crate::script::Model;
use crate::script::ScriptCall;
use crate::widget::{ButtonVisualState, KindState};

const SPELL: &str = "SPELL ";
const ITEM: &str = "ITEM ";
const MACRO: &str = "MACRO ";
const CLICK: &str = "CLICK ";

/// The argument after `prefix`, which `command` starts with in any case.
fn after<'c>(command: &'c str, prefix: &str) -> Option<&'c str> {
    let head = command.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &command[prefix.len()..])
}

/// One of the four command families a key binding can hold, by its prefix in any case.
pub(crate) fn is_direct(command: &str) -> bool {
    [SPELL, ITEM, MACRO, CLICK]
        .iter()
        .any(|prefix| after(command, prefix).is_some())
}

/// Between a direct action's key modifiers and the action ([`keyed`]); no command holds it.
const KEYED: char = '\u{1}';

/// `command` as the key dispatch holds it for a key with `modifiers`, as "ALT-SHIFT-": a direct
/// action carries them for its run ([`run_key`]), any other command is itself.
pub fn keyed(command: String, modifiers: &str) -> String {
    if modifiers.is_empty() || !is_direct(&command) {
        return command;
    }
    format!("{modifiers}{KEYED}{command}")
}

/// The target 4.3.4 picks: the player for SELFCAST, the focus for FOCUSCAST, else none.
fn modified_target(lua: &Lua) -> mlua::Result<Option<u64>> {
    if modified_clicks::is_modified(lua, Some("SELFCAST")) {
        return super::units::guid(lua, "player");
    }
    if modified_clicks::is_modified(lua, Some("FOCUSCAST")) {
        return super::units::guid(lua, "focus");
    }
    Ok(None)
}

fn cast_spell(lua: &Lua, name: &str) -> mlua::Result<()> {
    if name.is_empty() {
        return Ok(());
    }
    let spell = super::spell_named(lua, name);
    let target = modified_target(lua)?;
    super::placement::cast_at(lua, spell, target, Finish::Keep)?;
    Ok(())
}

fn use_item(lua: &Lua, name: &str) -> mlua::Result<()> {
    let found = super::items::find_by_arg(lua, Value::String(lua.create_string(name)?))?;
    let location = lua.create_table()?;
    match found.place {
        Some(super::items::FoundPlace::Worn(slot, _)) => {
            location.set("equipmentSlotIndex", slot)?;
        }
        Some(super::items::FoundPlace::Bag(bag, slot, _)) => {
            location.set("bagID", bag)?;
            location.set("slotIndex", slot)?;
        }
        None => return Ok(()),
    }
    let Some(guid) = super::items::instance(lua, Value::Table(location))? else {
        return Ok(());
    };
    let target = modified_target(lua)?;
    crate::script::calls::submit(
        lua,
        ScriptCall::PfuiClick(ClickAction::Item { guid, target }),
    )
}

/// `Macro::Execute::Saved`: index `x` when all digits, else the macro named `x`.
fn run_macro(lua: &Lua, arg: &str) -> mlua::Result<()> {
    let body = {
        let model = lua.app_data_ref::<Model>().expect("model app_data");
        let index = if !arg.is_empty() && arg.bytes().all(|b| b.is_ascii_digit()) {
            arg.parse::<usize>().unwrap_or(0)
        } else {
            model.macros.index_by_name(arg)
        };
        (index > 0)
            .then(|| model.macros.get(index))
            .flatten()
            .map(|m| (m.body.clone(), m.id))
    };
    if let Some((body, id)) = body {
        super::macro_run::run_body(lua, &body, Some(id), Some("LeftButton".to_string()));
    }
    Ok(())
}

/// The frame a `CLICK` names, as `GetClickFrame` finds it; `None` for none or the world frame.
fn click_frame(lua: &Lua, name: &str) -> mlua::Result<Option<Table>> {
    let Value::Function(find) = super::own_globals::get::<Value>(lua, "GetClickFrame")? else {
        return Ok(None);
    };
    let Value::Table(frame) = find.call::<Value>(name)? else {
        return Ok(None);
    };
    if let Value::Table(world) = lua.globals().get::<Value>("WorldFrame")? {
        if world == frame {
            return Ok(None);
        }
    }
    Ok(Some(frame))
}

/// A Button's state and whether it holds any Down and any Up click registration, as
/// `(state, down, up)`; `None` for any other kind.
fn button_of(
    model: &Model,
    h: crate::widget::FrameHandle,
) -> Option<(ButtonVisualState, bool, bool)> {
    match model.arena.frame(h).map(|f| &f.kind_state) {
        Some(KindState::Button(bs)) => {
            // Any registration of the edge's kind, whichever mouse button it names: the virtual
            // click tests the mask's whole byte.
            let registered = |suffix: &str| {
                bs.registered_clicks.iter().any(|s| {
                    s.len() >= suffix.len()
                        && s[s.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
                })
            };
            Some((bs.button_state(), registered("Down"), registered("Up")))
        }
        _ => None,
    }
}

/// `CSimpleButton::OnLayerMouseDown` / `OnLayerMouseUp` with a `btn`: the virtual click.
fn click(lua: &Lua, target: &str, down: bool) -> mlua::Result<bool> {
    let Some((name, button)) = target.split_once(':') else {
        return Ok(false);
    };
    let Some(frame) = click_frame(lua, name)? else {
        return Ok(false);
    };
    let h = frame_handle_of(lua, &frame)?;
    let Some(id) = lua
        .app_data_ref::<Model>()
        .expect("model app_data")
        .frame_to_id
        .get(&h)
        .copied()
    else {
        return Ok(false);
    };
    let script = if down { "OnMouseDown" } else { "OnMouseUp" };
    let btn = Value::String(lua.create_string(button)?);
    if let Err(e) = crate::script::event::fire_widget_handler(lua, id, script, vec![btn.clone()]) {
        lua.app_data_mut::<Model>()
            .expect("model app_data")
            .record_lua_error(&e);
    }
    let Some((state, wants_down, wants_up)) =
        button_of(&lua.app_data_ref::<Model>().expect("model app_data"), h)
    else {
        return Ok(true);
    };
    if down {
        if state == ButtonVisualState::Disabled {
            return Ok(true);
        }
        if wants_down {
            let _click =
                crate::script::protected::raise(lua, crate::script::protected::Event::Click);
            crate::script::button::click_button(lua, id, button, false);
        }
        let mut model = lua.app_data_mut::<Model>().expect("model app_data");
        crate::script::button::edge(&mut model, h, |bs| bs.on_mouse_down());
        return Ok(true);
    }
    if state != ButtonVisualState::Pushed {
        return Ok(true);
    }
    if wants_up {
        let now = crate::script::clock::now(lua);
        let double = {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            model
                .scripts
                .get(&h)
                .is_some_and(|s| s.contains("OnDoubleClick"))
                && model
                    .last_click
                    .get(&h)
                    .is_some_and(|&t| now - t <= crate::script::pointer::DOUBLE_CLICK_SECS)
        };
        let _click = crate::script::protected::raise(lua, crate::script::protected::Event::Click);
        if double {
            if let Err(e) =
                crate::script::event::fire_widget_handler(lua, id, "OnDoubleClick", vec![btn])
            {
                lua.app_data_mut::<Model>()
                    .expect("model app_data")
                    .record_lua_error(&e);
            }
        } else {
            crate::script::button::click_button(lua, id, button, false);
        }
        let mut model = lua.app_data_mut::<Model>().expect("model app_data");
        if model.arena.frame(h).is_some() {
            if double {
                model.last_click.remove(&h);
            } else {
                model.last_click.insert(h, now);
            }
        }
    }
    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
    crate::script::button::edge(&mut model, h, |bs| {
        if !bs.locked && bs.button_state() != ButtonVisualState::Disabled {
            bs.set_button_state(ButtonVisualState::Normal, false)
        } else {
            Default::default()
        }
    });
    Ok(true)
}

/// Run a direct-action `command` for a key's press (`down`) or release; `None` for any other
/// command, which the command table runs. `Some(handled)` otherwise: true for SPELL, ITEM and
/// MACRO, and for CLICK when the frame exists.
pub(crate) fn run_key(lua: &Lua, command: &str, down: bool) -> mlua::Result<Option<bool>> {
    let (modifiers, command) = command.split_once(KEYED).unwrap_or(("", command));
    let _hidden = modifier_keys::hide(lua, modifier_keys::parse(modifiers).0);
    if let Some(name) = after(command, SPELL) {
        if !down {
            cast_spell(lua, name)?;
        }
        return Ok(Some(true));
    }
    if let Some(name) = after(command, ITEM) {
        if !down {
            use_item(lua, name)?;
        }
        return Ok(Some(true));
    }
    if let Some(name) = after(command, MACRO) {
        if !down {
            run_macro(lua, name)?;
        }
        return Ok(Some(true));
    }
    if let Some(target) = after(command, CLICK) {
        return click(lua, target, down).map(Some);
    }
    Ok(None)
}

/// The typed `SetBinding*` and `SetOverrideBinding*` forms: each builds its command and hands it to
/// `SetBinding` (the engine's own: key normalization, the current set, `UPDATE_BINDINGS`, its
/// 1/nil result) or to `SetOverrideBinding`.
pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    let set_binding: Function = g.get("SetBinding")?;
    let set_override: Function = g.get("SetOverrideBinding")?;
    for (name, prefix, usage) in [
        (
            "SetBindingSpell",
            SPELL,
            "Usage: SetBindingSpell(\"KEY\", \"spellname\")",
        ),
        (
            "SetBindingItem",
            ITEM,
            "Usage: SetBindingItem(\"KEY\", \"itemname\")",
        ),
        (
            "SetBindingMacro",
            MACRO,
            "Usage: SetBindingMacro(\"KEY\", \"macroname\"|macroid)",
        ),
    ] {
        let set_binding = set_binding.clone();
        g.set(
            name,
            lua.create_function(move |_, (key, arg): (Value, Value)| {
                let (Some(key), Some(arg)) = (string(&key), string(&arg)) else {
                    return Err(mlua::Error::runtime(usage));
                };
                set_binding.call::<mlua::MultiValue>((key, format!("{prefix}{arg}")))
            })?,
        )?;
    }
    let set = set_binding.clone();
    g.set(
        "SetBindingClick",
        lua.create_function(move |_, (key, button, mouse): (Value, Value, Value)| {
            let (Some(key), Some(button)) = (string(&key), string(&button)) else {
                return Err(mlua::Error::runtime(
                    "Usage: SetBindingClick(\"KEY\", \"buttonName\"[, \"mouseButton\"])",
                ));
            };
            set.call::<mlua::MultiValue>((key, click_command(&button, string(&mouse))))
        })?,
    )?;
    for (name, prefix, usage) in [
        (
            "SetOverrideBindingSpell",
            SPELL,
            "Usage: SetOverrideBindingSpell(owner, isPriority, \"KEY\", \"spellname\")",
        ),
        (
            "SetOverrideBindingItem",
            ITEM,
            "Usage: SetOverrideBindingItem(owner, isPriority, \"KEY\", \"itemname\")",
        ),
        (
            "SetOverrideBindingMacro",
            MACRO,
            "Usage: SetOverrideBindingMacro(owner, isPriority, \"KEY\", \"macroname\"|macroid)",
        ),
    ] {
        let set_override = set_override.clone();
        g.set(
            name,
            lua.create_function(
                move |lua, (owner, priority, key, arg): (Value, Value, Value, Value)| {
                    let (true, Some(key), Some(arg)) =
                        (is_frame(lua, &owner), string(&key), string(&arg))
                    else {
                        return Err(mlua::Error::runtime(usage));
                    };
                    set_override.call::<()>((owner, priority, key, format!("{prefix}{arg}")))
                },
            )?,
        )?;
    }
    g.set(
        "SetOverrideBindingClick",
        lua.create_function(
            move |lua, (owner, priority, key, button, mouse): (Value, Value, Value, Value, Value)| {
                let (true, Some(key), Some(button)) =
                    (is_frame(lua, &owner), string(&key), string(&button))
                else {
                    return Err(mlua::Error::runtime(
                        "Usage: SetOverrideBindingClick(owner, isPriority, \"KEY\", \
                         \"buttonName\"[, \"mouseButton\"])",
                    ));
                };
                set_override.call::<()>((
                    owner,
                    priority,
                    key,
                    click_command(&button, string(&mouse)),
                ))
            },
        )?,
    )?;
    Ok(())
}

/// `CLICK <button>:<mouseButton>`, LeftButton by default.
fn click_command(button: &str, mouse: Option<String>) -> String {
    format!(
        "CLICK {button}:{}",
        mouse.as_deref().unwrap_or("LeftButton")
    )
}

fn is_frame(lua: &Lua, value: &Value) -> bool {
    matches!(value, Value::Table(t) if frame_handle_of(lua, t).is_ok())
}

/// A string argument as `lua_isstring` reads it: a number counts.
fn string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.to_string_lossy()),
        Value::Integer(n) => Some(n.to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}
