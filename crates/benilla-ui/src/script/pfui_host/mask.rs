//! ClassicAPI's masks. `texture:SetMask(file)` and XML's `mask` give a texture a file whose alpha
//! stands in for the texture's own, over the texture's drawn corners. A `MaskTexture`
//! (`frame:CreateMaskTexture`, XML `<MaskTexture>`) is a texture that is never drawn itself and
//! cuts each texture it is added to, wherever it lies, shown or hidden; a texture takes three. One
//! with a mask that has no image or no place draws whole.
//!
//! Follows ClassicAPI's `texture/Mask.cpp`.

use mlua::{Function, Lua, MultiValue, Table, Value};

use crate::layout::Rect;
use crate::script::binding_abi::{is_number, optional_string};
use crate::script::extract::modified_rect;
use crate::script::object::decode_id;
use crate::script::region::{region_handle_of, texture_name_verdict, FileLoad};
use crate::script::types::{MaskPiece, RegionData, TextureMasks};
use crate::script::{Model, REG_FRAME_METHODS, REG_TEXTURE_METHODS};
use crate::widget::RegionHandle;

use super::client_errors::pending_error;
use super::own_methods;
use super::region_types::RegionType;
use super::shape::drawn_corners;

/// How many mask textures one texture takes.
const MOST: usize = 3;

pub(crate) const FULL: &str = "Texture already has the maximum number of mask textures (3)";

/// What cuts one texture ([`super::shape::RegionShape::masks`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Masks {
    /// `SetMask`'s file.
    file: Option<String>,
    /// The mask textures added to it, the first added first.
    added: Vec<RegionHandle>,
}

pub(crate) fn is_mask(model: &Model, rh: RegionHandle) -> bool {
    RegionType::of(model, rh) == Some(RegionType::Mask)
}

/// Make a texture a mask. It lays out while hidden from here on, as a hidden mask still cuts.
pub(crate) fn make(lua: &Lua, texture: &Table) -> mlua::Result<()> {
    let rh = region_handle_of(lua, texture)?;
    {
        let mut model = lua.app_data_mut::<Model>().expect("model");
        let data = model.region_data.entry(rh).or_default();
        data.shape.get_or_insert_with(Default::default).is_mask = true;
        model.undefer_region(rh);
    }
    RegionType::Mask.take(lua, texture)
}

/// Add `mask` to `texture`, which one it has already leaves as it was: whether it had room, which
/// is asked first.
pub(crate) fn add(model: &mut Model, texture: RegionHandle, mask: RegionHandle) -> bool {
    let data = model.region_data.entry(texture).or_default();
    let added = &mut data.shape.get_or_insert_with(Default::default).masks.added;
    if added.len() >= MOST {
        return false;
    }
    if !added.contains(&mask) {
        added.push(mask);
    }
    true
}

/// `SetMask`: an empty name or a file that does not load leaves the texture without one.
fn set_file(model: &mut Model, texture: RegionHandle, file: &str) {
    let found = !file.is_empty() && texture_name_verdict(model, file) != FileLoad::Failed;
    let data = model.region_data.entry(texture).or_default();
    data.shape.get_or_insert_with(Default::default).masks.file = found.then(|| file.to_string());
}

/// What cuts the texture drawn at `rect`, `scale` root units to one of its own.
pub(crate) fn drawn(
    model: &Model,
    data: &RegionData,
    rect: Option<Rect>,
    scale: f32,
) -> Option<TextureMasks> {
    let shape = data.shape.as_deref()?;
    let masks = &shape.masks;
    if masks.file.is_none() && masks.added.is_empty() {
        return None;
    }
    let mut pieces = Vec::new();
    if let Some(file) = &masks.file {
        // Deviation: over a line the file lies along the line as it is drawn, where the DLL's lies
        // over the upright box around the two ends (its corner transform knows no line), because a
        // mask is the texture's own shape and a slanted line would keep what little of the box's
        // picture it crosses.
        pieces.push(MaskPiece {
            path: Some(file.clone()),
            color: None,
            wrap: false,
            corners: frame_of(drawn_corners(data, rect?, scale))?,
        });
    }
    for &mask in &masks.added {
        let data = model.region_data.get(&mask)?;
        let color = data.tex.fill().map(crate::color::Rgba8::to_f32);
        let path = data.tex.path().clone();
        if path.is_none() && color.is_none() {
            return None;
        }
        let mut rect = model.region_rect(mask)?;
        if data.tex_coord_modifies_rect {
            rect = modified_rect(rect, data.tex_coords);
        }
        let owner = model.arena.region(mask)?.owner;
        let scale = crate::script::object::layout_scale(model, owner);
        pieces.push(MaskPiece {
            path,
            color,
            wrap: data.tex.wrap(),
            corners: frame_of(drawn_corners(data, rect, scale))?,
        });
    }
    Some(TextureMasks {
        pieces,
        file: masks.file.is_some(),
    })
}

/// The bottom left, bottom right and top left of the corners `[TL, TR, BR, BL]`; none for corners
/// with no area.
fn frame_of([tl, _, br, bl]: [[f32; 2]; 4]) -> Option<[[f32; 2]; 3]> {
    const LEAST: f32 = 1e-6;
    let along = [br[0] - bl[0], br[1] - bl[1]];
    let up = [tl[0] - bl[0], tl[1] - bl[1]];
    let area = along[0] * up[1] - up[0] * along[1];
    (area.abs() >= LEAST).then_some([bl, br, tl])
}

/// A mask argument: a `MaskTexture`'s object, nothing for any other value.
fn mask_arg(lua: &Lua, value: &Value) -> Option<RegionHandle> {
    let Value::Table(object) = value else {
        return None;
    };
    let id = decode_id(object).ok()?;
    let model = lua.app_data_ref::<Model>().expect("model");
    let rh = *model.id_to_region.get(&id)?;
    is_mask(&model, rh).then_some(rh)
}

/// The mask textures of `texture`, those alone that still exist.
fn added(model: &Model, texture: RegionHandle) -> Vec<RegionHandle> {
    let shape = model
        .region_data
        .get(&texture)
        .and_then(|d| d.shape.as_deref());
    let added = shape.map(|s| s.masks.added.as_slice()).unwrap_or_default();
    let mut added = added.to_vec();
    added.retain(|&rh| model.arena.region(rh).is_some());
    added
}

/// `CreateMaskTexture([name, drawLayer, templateName, subLevel])`: the frame's own `CreateTexture`,
/// made a mask.
fn create(lua: &Lua, frame: &Table, args: &MultiValue) -> mlua::Result<Table> {
    let nth = |n: usize| args.get(n).cloned().unwrap_or(Value::Nil);
    if !nth(3).is_nil() {
        let level = is_number(lua, nth(3)).unwrap_or(0.0) as i32;
        if !(-8..=7).contains(&level) {
            let message = "Sublevel must be between -8 and 7";
            return Err(mlua::Error::runtime(message));
        }
    }
    let mask: Table = own_methods::call(lua, frame, "CreateTexture", (nth(0), nth(1), nth(2)))?;
    make(lua, &mask)?;
    Ok(mask)
}

/// `GetMaskTexture(index)`: the index from 0 to 2^32 - 1, lowered by one and truncated.
fn nth_mask(lua: &Lua, texture: &Table, index: &Value) -> mlua::Result<Value> {
    const USAGE: &str = "Usage: local mask = self:GetMaskTexture(index)";
    let rh = region_handle_of(lua, texture)?;
    if index.is_nil() {
        return Err(mlua::Error::runtime(USAGE));
    }
    let index = is_number(lua, index.clone()).unwrap_or(-1.0);
    if !(0.0..=4_294_967_295.0).contains(&index) {
        return Err(mlua::Error::runtime(format!(
            "outside of expected range 0 to 4294967295 - {USAGE}"
        )));
    }
    let id = {
        let mut model = lua.app_data_mut::<Model>().expect("model");
        let masks = added(&model, rh);
        let at = (index >= 1.0).then_some((index - 1.0) as usize);
        let mask = at.and_then(|i| masks.get(i).copied());
        mask.map(|rh| model.region_id(rh))
    };
    match id {
        Some(id) => crate::script::region::region_wrapper(lua, id).map(Value::Table),
        None => Ok(Value::Nil),
    }
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let textures: Table = lua.named_registry_value(REG_TEXTURE_METHODS)?;
    let set_mask: Function = lua.create_function(|lua, (texture, file): (Table, Value)| {
        let rh = region_handle_of(lua, &texture)?;
        let file = optional_string(lua, &file)
            .ok_or_else(|| mlua::Error::runtime("Usage: self:SetMask(file)"))?;
        let mut model = lua.app_data_mut::<Model>().expect("model");
        set_file(&mut model, rh, &file);
        Ok(MultiValue::new())
    })?;
    textures.set("SetMask", set_mask)?;
    let add_mask = lua.create_function(|lua, (texture, mask): (Table, Value)| {
        let rh = region_handle_of(lua, &texture)?;
        let mask = mask_arg(lua, &mask)
            .ok_or_else(|| mlua::Error::runtime("Usage: self:AddMaskTexture(mask)"))?;
        let mut model = lua.app_data_mut::<Model>().expect("model");
        if add(&mut model, rh, mask) {
            return Ok(MultiValue::new());
        }
        let name = model.arena.region(rh).and_then(|r| r.name.clone());
        drop(model);
        let method = Some("AddMaskTexture");
        Err(pending_error(lua, name.as_deref(), method, FULL))
    })?;
    textures.set("AddMaskTexture", add_mask)?;
    let remove_mask = lua.create_function(|lua, (texture, mask): (Table, Value)| {
        let rh = region_handle_of(lua, &texture)?;
        let mask = mask_arg(lua, &mask)
            .ok_or_else(|| mlua::Error::runtime("Usage: self:RemoveMaskTexture(mask)"))?;
        let mut model = lua.app_data_mut::<Model>().expect("model");
        let shape = model.region_data.get_mut(&rh);
        if let Some(shape) = shape.and_then(|d| d.shape.as_deref_mut()) {
            shape.masks.added.retain(|&m| m != mask);
        }
        Ok(MultiValue::new())
    })?;
    textures.set("RemoveMaskTexture", remove_mask)?;
    let count = lua.create_function(|lua, texture: Table| {
        let rh = region_handle_of(lua, &texture)?;
        let model = lua.app_data_ref::<Model>().expect("model");
        Ok(added(&model, rh).len())
    })?;
    textures.set("GetNumMaskTextures", count)?;
    let get = lua
        .create_function(|lua, (texture, index): (Table, Value)| nth_mask(lua, &texture, &index))?;
    textures.set("GetMaskTexture", get)?;
    let frames: Table = lua.named_registry_value(REG_FRAME_METHODS)?;
    let create =
        lua.create_function(|lua, (frame, args): (Table, MultiValue)| create(lua, &frame, &args))?;
    frames.set("CreateMaskTexture", create)
}
