//! An object's method as its type has it, past a field of the same name on the object. A mixin puts
//! its functions on the object before the element loads, and ClassicAPI's loader calls the engine's
//! functions, so `<Button mixin="M" text="Buy">` with an `M:SetText` keeps `text=` the engine's.
//!
//! Follows ClassicAPI's `xml/NativeSetters.cpp`, `frame/Defaults.cpp`.

use mlua::{FromLuaMulti, Function, IntoLuaMulti, Lua, MultiValue, Table, Value};

use crate::framexml::Element;
use crate::script::object::{decode_id, frame_meta_for};
use crate::script::{
    Model, REG_FONTSTRING_METHODS, REG_FRAME_METHODS, REG_REGION_METHODS, REG_TEXTURE_METHODS,
    REG_TITLE_METHODS,
};
use crate::widget::RegionKind;

use super::pointer_order::Target;
use super::region_types::RegionType;

/// Give every frame, texture, font string and title region the method `name`.
pub(super) fn on_every_object(lua: &Lua, name: &str, method: Function) -> mlua::Result<()> {
    for registry in [
        REG_FRAME_METHODS,
        REG_REGION_METHODS,
        REG_TEXTURE_METHODS,
        REG_FONTSTRING_METHODS,
        REG_TITLE_METHODS,
    ] {
        let methods: Table = lua.named_registry_value(registry)?;
        methods.set(name, method.clone())?;
    }
    Ok(())
}

/// The frame or the region that `this` is.
pub(super) fn object_of(lua: &Lua, this: &Table) -> mlua::Result<Target> {
    let id = decode_id(this)?;
    let model = lua.app_data_ref::<Model>().expect("model");
    let frame = model.id_to_frame.get(&id).copied().map(Target::Frame);
    let region = || model.id_to_region.get(&id).copied().map(Target::Region);
    frame
        .or_else(region)
        .ok_or_else(|| mlua::Error::runtime(crate::script::object::ERR_WRONG_TYPE))
}

/// `name` in the method table of `object`'s type, a base's included.
pub(crate) fn find(lua: &Lua, object: &Table, name: &str) -> mlua::Result<Option<Function>> {
    let method: Value = match methods(lua, object)? {
        Some(methods) => methods.get(name)?,
        None => Value::Nil,
    };
    Ok(match method {
        Value::Function(method) => Some(method),
        _ => None,
    })
}

/// The method table of a frame's or a region's type, or of the layer's own class for a script object
/// (an animation, a scene's actor).
fn methods(lua: &Lua, object: &Table) -> mlua::Result<Option<Table>> {
    let class = || match object.metatable() {
        Some(meta) => match meta.raw_get("__index")? {
            Value::Table(methods) => Ok(Some(methods)),
            _ => Ok(None),
        },
        None => Ok(None),
    };
    let Ok(id) = decode_id(object) else {
        return class();
    };
    let (frame, region, further) = {
        let model = lua.app_data_ref::<Model>().expect("model");
        let frame = model.id_to_frame.get(&id);
        let region = model.id_to_region.get(&id);
        (
            frame.map(|&h| model.arena.frame(h).map(|f| f.kind)),
            region.and_then(|&rh| Some(model.arena.region(rh)?.kind)),
            region.and_then(|&rh| RegionType::of(&model, rh)),
        )
    };
    if let Some(further) = further {
        return further.methods(lua).map(Some);
    }
    if let Some(kind) = frame {
        return frame_meta_for(lua, kind)?.raw_get("__index").map(Some);
    }
    let leaf = match region {
        Some(RegionKind::Texture) => REG_TEXTURE_METHODS,
        Some(RegionKind::FontString) => REG_FONTSTRING_METHODS,
        Some(RegionKind::Title) => REG_TITLE_METHODS,
        None => return class(),
    };
    lua.named_registry_value(leaf).map(Some)
}

/// Call `name` of `object`'s type on it; an error for a type without it.
pub(crate) fn call<R: FromLuaMulti>(
    lua: &Lua,
    object: &Table,
    name: &str,
    args: impl IntoLuaMulti,
) -> mlua::Result<R> {
    let Some(method) = find(lua, object, name)? else {
        return Err(mlua::Error::runtime(format!(
            "attempt to call method '{name}' (a nil value)"
        )));
    };
    let mut args = args.into_lua_multi(lua)?;
    args.push_front(Value::Table(object.clone()));
    method.call(args)
}

/// One XML node being loaded into `object`, whose attributes go through its type's setters.
pub(super) struct Node<'a> {
    pub(super) lua: &'a Lua,
    pub(super) el: &'a Element,
    pub(super) object: &'a Table,
}

impl<'a> Node<'a> {
    pub(super) fn new(lua: &'a Lua, el: &'a Element, object: &'a Table) -> Self {
        Node { lua, el, object }
    }

    /// An attribute that is there and not empty.
    pub(super) fn attr(&self, name: &str) -> Option<&'a str> {
        self.el.attr(name).filter(|v| !v.is_empty())
    }

    /// Call `setter`, which a type without it skips.
    pub(super) fn set(&self, setter: &str, args: impl IntoLuaMulti) -> mlua::Result<()> {
        if find(self.lua, self.object, setter)?.is_none() {
            return Ok(());
        }
        call(self.lua, self.object, setter, args)
    }

    /// Each attribute that is a flag, present and not empty, through its setter.
    pub(super) fn set_flags(&self, flags: &[(&str, &str)]) -> mlua::Result<()> {
        for (attr, setter) in flags {
            if let Some(on) = self.el.attr_bool_opt(attr) {
                self.set(setter, on)?;
            }
        }
        Ok(())
    }

    /// `setter(name, ...)`.
    pub(super) fn set_names<'n>(
        &self,
        setter: &str,
        names: impl Iterator<Item = &'n str>,
    ) -> mlua::Result<()> {
        let names = names
            .map(|name| self.lua.create_string(name).map(Value::String))
            .collect::<mlua::Result<Vec<_>>>()?;
        self.set(setter, MultiValue::from_vec(names))
    }
}

/// The names in an attribute that lists them, `at` between two.
pub(super) fn split<'a>(list: &'a str, at: &'a [char]) -> impl Iterator<Item = &'a str> {
    list.split(at).filter(|name| !name.is_empty())
}
