//! ClassicAPI's PlayerModel animation and subject methods (`model/Animation.cpp`,
//! `model/Subject.cpp`), and `Model:SetGlow` (`model/Glow.cpp`).
//!
//! `SetAnimation(anim [, variation])` and `FreezeAnimation(anim, variation, frame)` give the pane
//! a resting animation in place of Stand, 4.3.4's `m_sequence`
//! ([`crate::widget::PaneRest`]): each paint arms it again when the copy plays anything else,
//! so it loops, and a turn does not shuffle over it. A freeze plays it at speed 0 from `frame` ms
//! and never ends. A new build of the pane's model drops it. `SetDoBlend` / `GetDoBlend` say
//! whether that arm blends. `HasAnimation(anim)` asks whether the loaded model owns the id
//! (its AnimationLookup row), false until it has loaded.
//!
//! `SetUnit(unit)` answers whether the client holds the unit the pane now stores, and
//! `CanSetUnit(unit)` the same of the token alone, with nothing set. `GetDisplayInfo()` reads the
//! display the pane shows: its display (`SetDisplayInfo`, `SetCreature`), else its unit's
//! `UNIT_FIELD_DISPLAYID`, else 0.
//!
//! `SetRotation(rad, animate)` with `animate` given and false stores the facing alone: no shuffle,
//! and no wait before the rest plays again (`model/Rotation.cpp`).
//!
//! `SetGlow(value)` checks its argument and changes nothing: in 4.3.4 only the glue's ModelFFX
//! has a glow to set.
//!
//! Installed by the layer, so a stock PlayerModel keeps 1.12's surface. Follows ClassicAPI's
//! `model/Animation.cpp`.

use mlua::{Function, Lua, MultiValue, Table, Value};

use crate::script::binding_abi::float_arg;
use crate::script::live::ask;
use crate::script::modelframe::{with_model, REG_PLAYERMODEL_METHODS, SET_ROTATION_USAGE};
use crate::script::Model;
use crate::widget::PaneRest;

use super::model_scene::UnitDisplayQuery;

/// `lua_isnumber`: a number, or a string that reads as one.
fn number(lua: &Lua, v: Value) -> mlua::Result<Option<f64>> {
    lua.coerce_number(v)
}

/// The pane rests on `anim` from its next paint ([`PaneRest`]).
fn rest(
    lua: &Lua,
    this: &Table,
    anim: f64,
    variation: i32,
    frozen: bool,
    frame: f64,
) -> mlua::Result<()> {
    with_model(lua, this, |m| {
        if let Some(c) = &mut m.character {
            c.rest = Some(PaneRest {
                anim_id: anim as u32,
                variation,
                frozen,
                frame_ms: if frame > 0.0 { frame as u32 } else { 0 },
                pending: true,
                serial: 0,
            });
        }
    })
}

/// The client holds the unit `guid` names, so a pane can build from it (type mask 8).
fn held(lua: &Lua, guid: u64) -> bool {
    guid != 0 && ask(lua, &UnitDisplayQuery(guid)).flatten().is_some()
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    if let Some(methods) =
        lua.named_registry_value::<Option<Table>>(crate::script::modelframe::REG_MODEL_METHODS)?
    {
        methods.set(
            "SetGlow",
            lua.create_function(|lua, (this, value): (Table, Value)| {
                with_model(lua, &this, |_| ())?;
                if number(lua, value)?.is_none() {
                    let name = super::message_history::display_name(&this)?;
                    return Err(mlua::Error::runtime(format!(
                        "Usage: {name}:SetGlow(value)"
                    )));
                }
                Ok(())
            })?,
        )?;
    }
    let Some(methods) = lua.named_registry_value::<Option<Table>>(REG_PLAYERMODEL_METHODS)? else {
        return Ok(()); // Glue has no PlayerModel.
    };
    methods.set(
        "SetAnimation",
        lua.create_function(|lua, (this, anim, variation): (Table, Value, Value)| {
            with_model(lua, &this, |_| ())?;
            let Some(anim) = number(lua, anim)? else {
                return Err(mlua::Error::runtime(
                    "Usage: SetAnimation(animation [, variation])",
                ));
            };
            let variation = number(lua, variation)?.map_or(0, |v| v as i32);
            rest(lua, &this, anim, variation, false, 0.0)
        })?,
    )?;
    methods.set(
        "FreezeAnimation",
        lua.create_function(
            |lua, (this, anim, variation, frame): (Table, Value, Value, Value)| {
                with_model(lua, &this, |_| ())?;
                let (Some(anim), Some(variation), Some(frame)) = (
                    number(lua, anim)?,
                    number(lua, variation)?,
                    number(lua, frame)?,
                ) else {
                    return Err(mlua::Error::runtime(
                        "Usage: FreezeAnimation(animation, variation, frame)",
                    ));
                };
                rest(lua, &this, anim, variation as i32, true, frame)
            },
        )?,
    )?;
    methods.set(
        "SetDoBlend",
        lua.create_function(|lua, (this, blend): (Table, Value)| {
            // `Game::Lua::ToBoolean(L, 2)`: Lua truth.
            let blend = !matches!(blend, Value::Nil | Value::Boolean(false));
            with_model(lua, &this, |m| {
                if let Some(c) = &mut m.character {
                    c.do_blend = blend;
                }
            })
        })?,
    )?;
    methods.set(
        "GetDoBlend",
        lua.create_function(|lua, this: Table| {
            with_model(lua, &this, |m| {
                m.character.as_ref().is_some_and(|c| c.do_blend)
            })
        })?,
    )?;
    methods.set(
        "HasAnimation",
        lua.create_function(|lua, (this, anim): (Table, Value)| {
            with_model(lua, &this, |_| ())?;
            let Some(anim) = number(lua, anim)? else {
                return Err(mlua::Error::runtime("Usage: HasAnimation(animation)"));
            };
            let Ok(id) = u16::try_from(anim as u32) else {
                return Ok(false);
            };
            let (path, owned) = with_model(lua, &this, |m| {
                let owned = m.character.as_ref().and_then(|c| {
                    let copy = c.copy.filter(|_| !c.pending())?;
                    let (build, ids) = c.owned.as_ref()?;
                    (*build == copy.build).then(|| ids.contains(&id))
                });
                (m.path.clone(), owned)
            })?;
            // A file `SetModel` put there: its facts, once loaded.
            if let Some(path) = path {
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                return Ok(model.model_facts_for(&path).is_some_and(|f| f.owns(id)));
            }
            Ok(owned.unwrap_or(false))
        })?,
    )?;
    methods.set(
        "CanSetUnit",
        lua.create_function(|lua, (this, unit): (Table, Value)| {
            with_model(lua, &this, |_| ())?;
            let token = match &unit {
                Value::String(s) => s.to_string_lossy(),
                Value::Integer(_) | Value::Number(_) => lua
                    .coerce_string(unit)?
                    .map_or_else(String::new, |s| s.to_string_lossy()),
                _ => return Err(mlua::Error::runtime("Usage: CanSetUnit(unit)")),
            };
            Ok(super::auras::unit_guid(lua, &token).is_some_and(|guid| held(lua, guid)))
        })?,
    )?;
    let stock: Function = methods.get("SetUnit")?;
    methods.set(
        "SetUnit",
        lua.create_function(move |lua, (this, unit): (Table, Value)| {
            stock.call::<()>((this.clone(), unit))?;
            let guid = with_model(lua, &this, |m| m.character.as_ref().map_or(0, |c| c.guid))?;
            Ok(held(lua, guid))
        })?,
    )?;
    let stock: Function = methods.get("SetRotation")?;
    methods.set(
        "SetRotation",
        lua.create_function(move |lua, args: MultiValue| {
            let mut given = args.iter().cloned();
            let (this, angle, animate) = (given.next(), given.next(), given.next());
            // Absent is true; nil is false.
            let animate = !matches!(animate, Some(Value::Nil | Value::Boolean(false)));
            let (Some(Value::Table(this)), false) = (this, animate) else {
                return stock.call::<()>(args);
            };
            with_model(lua, &this, |_| ())?;
            let angle = float_arg(lua, angle.unwrap_or(Value::Nil), SET_ROTATION_USAGE)?;
            with_model(lua, &this, |m| m.facing = angle as f32)
        })?,
    )?;
    methods.set(
        "GetDisplayInfo",
        lua.create_function(|lua, this: Table| {
            let (display, guid) = with_model(lua, &this, |m| {
                m.character.as_ref().map_or((0, 0), |c| (c.display, c.guid))
            })?;
            if display != 0 {
                return Ok(display);
            }
            if guid == 0 {
                return Ok(0);
            }
            Ok(ask(lua, &UnitDisplayQuery(guid)).flatten().unwrap_or(0))
        })?,
    )
}
