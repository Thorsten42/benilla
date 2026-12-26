//! `object:SetIgnoreParentAlpha(ignore)` and `object:IsIgnoringParentAlpha()` of frames, textures and
//! font strings: a frame that ignores its parent's alpha draws at its own, by which its children
//! multiply ([`crate::widget::WidgetArena::set_ignore_parent_alpha`]), and a region at its own
//! whatever its frame's ([`crate::script::types::RegionData::owner_alpha`]). The XML attribute
//! `ignoreParentAlpha` sets it, a template's ahead of the element's.
//!
//! Follows ClassicAPI's `frame/IgnoreParentAlpha.cpp`, `frame/Alpha.cpp`.

use mlua::{Lua, Table, Value};

use super::client_errors::bool_arg;
use super::own_methods::{object_of, on_every_object};
use super::pointer_order::Target;
use crate::script::Model;

const USAGE: &str = "self:SetIgnoreParentAlpha(ignore)";

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    on_every_object(
        lua,
        "SetIgnoreParentAlpha",
        lua.create_function(|lua, (this, ignore): (Table, Value)| {
            let object = object_of(lua, &this)?;
            let ignore = bool_arg(&ignore, 2, USAGE)?;
            let mut model = lua.app_data_mut::<Model>().expect("model");
            match object {
                Target::Frame(h) => model.arena.set_ignore_parent_alpha(h, ignore),
                Target::Region(rh) => {
                    model
                        .region_data
                        .entry(rh)
                        .or_default()
                        .ignores_parent_alpha = ignore;
                }
            }
            Ok(())
        })?,
    )?;
    on_every_object(
        lua,
        "IsIgnoringParentAlpha",
        lua.create_function(|lua, this: Table| {
            let object = object_of(lua, &this)?;
            let model = lua.app_data_ref::<Model>().expect("model");
            Ok(match object {
                Target::Frame(h) => model.arena.ignores_parent_alpha(h),
                Target::Region(rh) => model
                    .region_data
                    .get(&rh)
                    .is_some_and(|data| data.ignores_parent_alpha),
            })
        })?,
    )
}
