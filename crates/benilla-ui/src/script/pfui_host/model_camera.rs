//! ClassicAPI's `PlayerModel:SetPortraitZoom(zoom)`, `SetCamDistanceScale(scale)` and
//! `RefreshCamera()`, 4.3.4's character pane camera steps: the pane's own camera moved toward the
//! model's portrait camera and its distance scaled ([`crate::widget::PaneZoom`], which the host
//! applies), and the pane's own camera installed again over a `SetCamera` one whenever a setting
//! changes or `RefreshCamera` asks, once the copy stands (`Reconfigure`). Installed by the layer.
//! Follows ClassicAPI's `model/Camera.cpp`.

use mlua::{Lua, Table, Value};

use crate::script::modelframe::{with_model, REG_PLAYERMODEL_METHODS};
use crate::widget::{CopyCamera, ModelState, PaneZoom};

/// `Reconfigure`: a copy that stands takes the pane's own camera again, settings included; one on
/// its way takes it from its ready hook.
fn reconfigure(m: &mut ModelState) {
    if let Some(c) = m
        .character
        .as_mut()
        .filter(|c| c.copy.is_some() && !c.pending())
    {
        c.camera = CopyCamera::Pane;
    }
}

/// `Game::Lua::IsNumber(L, 2)`: a number or a numeric string.
fn number(lua: &Lua, v: &Value) -> Option<f64> {
    match v {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(n) => Some(*n),
        Value::String(_) => lua.coerce_number(v.clone()).ok().flatten(),
        _ => None,
    }
}

/// Set one setting; a change reconfigures.
fn set(lua: &Lua, this: &Table, f: impl FnOnce(&mut PaneZoom)) -> mlua::Result<()> {
    with_model(lua, this, |m| {
        let Some(c) = m.character.as_mut() else {
            return;
        };
        let was = c.zoom;
        f(&mut c.zoom);
        if c.zoom != was {
            reconfigure(m);
        }
    })
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let Some(methods) = lua.named_registry_value::<Option<Table>>(REG_PLAYERMODEL_METHODS)? else {
        return Ok(()); // Glue has no PlayerModel.
    };
    methods.set(
        "SetPortraitZoom",
        lua.create_function(|lua, (this, zoom): (Table, Value)| {
            let zoom = number(lua, &zoom)
                .ok_or_else(|| mlua::Error::runtime("Usage: SetPortraitZoom(zoom)"))?;
            set(lua, &this, |z| z.portrait = zoom as f32)
        })?,
    )?;
    methods.set(
        "SetCamDistanceScale",
        lua.create_function(|lua, (this, scale): (Table, Value)| {
            let scale = number(lua, &scale)
                .ok_or_else(|| mlua::Error::runtime("Usage: SetCamDistanceScale(scale)"))?;
            if scale <= 0.0 {
                return Err(mlua::Error::runtime(
                    "SetCamDistanceScale: Scale value must be greater than 0",
                ));
            }
            let scale = if scale >= 0.1 { scale as f32 } else { 0.1 };
            set(lua, &this, |z| z.distance = scale)
        })?,
    )?;
    methods.set(
        "RefreshCamera",
        lua.create_function(|lua, this: Table| with_model(lua, &this, reconfigure))?,
    )
}
