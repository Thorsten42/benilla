//! ClassicAPI's two further kinds of texture, a `Line` ([`super::line`]) and a `MaskTexture`
//! ([`super::mask`]): a texture the engine made, whose object then answers its type's own name and
//! methods first and a Texture's behind them, all but the four that attach masks.
//!
//! Follows ClassicAPI's `texture/Line.cpp` and `texture/Mask.cpp`.

use mlua::{Function, Lua, Table, Value};

use crate::script::binding_abi::optional_string;
use crate::script::{Model, REG_TEXTURE_METHODS};
use crate::widget::RegionHandle;

/// What a texture has become.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RegionType {
    Line,
    Mask,
}

/// The methods a Texture alone has.
const TEXTURE_ONLY: [&str; 4] = [
    "AddMaskTexture",
    "RemoveMaskTexture",
    "GetNumMaskTextures",
    "GetMaskTexture",
];

impl RegionType {
    /// What `GetObjectType` answers.
    fn name(self) -> &'static str {
        match self {
            RegionType::Line => "Line",
            RegionType::Mask => "MaskTexture",
        }
    }

    /// Registry key of the type's metatable.
    fn key(self) -> &'static str {
        match self {
            RegionType::Line => "benilla.pfui.line_meta",
            RegionType::Mask => "benilla.pfui.mask_texture_meta",
        }
    }

    /// What an element of this tag in a layer is made.
    pub(crate) fn of_tag(tag: &str) -> Option<Self> {
        [RegionType::Line, RegionType::Mask]
            .into_iter()
            .find(|kind| tag.eq_ignore_ascii_case(kind.name()))
    }

    pub(super) fn of(model: &Model, rh: RegionHandle) -> Option<Self> {
        let shape = model.region_data.get(&rh)?.shape.as_deref()?;
        if shape.line.is_some() {
            Some(RegionType::Line)
        } else if shape.is_mask {
            Some(RegionType::Mask)
        } else {
            None
        }
    }

    /// The type's method table, its own methods in it and a Texture's behind them.
    pub(crate) fn methods(self, lua: &Lua) -> mlua::Result<Table> {
        lua.named_registry_value::<Table>(self.key())?
            .raw_get("__index")
    }

    /// Give a texture's object the type's methods.
    pub(super) fn take(self, lua: &Lua, texture: &Table) -> mlua::Result<()> {
        texture.set_metatable(Some(lua.named_registry_value(self.key())?))
    }
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    for kind in [RegionType::Line, RegionType::Mask] {
        let textures: Table = lua.named_registry_value(REG_TEXTURE_METHODS)?;
        let methods = lua.create_table()?;
        let name = kind.name();
        methods.set(
            "GetObjectType",
            lua.create_function(move |_, _: Table| Ok(name))?,
        )?;
        let texture = textures.clone();
        methods.set(
            "IsObjectType",
            lua.create_function(move |lua, (this, want): (Table, Value)| {
                if optional_string(lua, &want).is_some_and(|w| w.eq_ignore_ascii_case(name)) {
                    return Ok(Value::Number(1.0));
                }
                texture
                    .get::<Function>("IsObjectType")?
                    .call::<Value>((this, want))
            })?,
        )?;
        let behind = lua.create_table()?;
        behind.set(
            "__index",
            lua.create_function(move |_, (_, key): (Table, Value)| {
                let texture_only = matches!(&key, Value::String(s)
                    if TEXTURE_ONLY.iter().any(|m| s.as_bytes() == m.as_bytes()));
                if texture_only {
                    return Ok(Value::Nil);
                }
                textures.get::<Value>(key)
            })?,
        )?;
        methods.set_metatable(Some(behind))?;
        let meta = lua.create_table()?;
        meta.raw_set("__index", methods)?;
        lua.set_named_registry_value(kind.key(), meta)?;
    }
    Ok(())
}
