//! ClassicAPI's wrap modes and tiling: the wrap a texture's file loads with
//! (`SetTexture(file, wrapModeHorizontal, wrapModeVertical)`, `hWrapMode`/`vWrapMode`, a tiled
//! axis), and the repeat count a tiled axis takes as its texture coordinates.
//!
//! Deviation: an image has one wrap flag here, for both axes, where the DLL loads a repeat per
//! axis; an axis repeats with the other, which shows only where its coordinates leave 0..1.
//!
//! Follows ClassicAPI's `texture/Wrap.cpp` and `texture/Tile.cpp`.

use crate::script::region::{apply_texture_name, region_handle_of, texture_name_verdict, FileLoad};
use crate::script::texel::TexSet;
use crate::script::types::TexCoords;
use crate::script::Model;
use crate::widget::RegionHandle;
use mlua::{Lua, Table, Value};

/// Registry key of the table `modern_widgets.lua` and `engine.lua` take: `tile` and `count`, and
/// the `atlasRepeat` the latter adds.
pub const TILE_ENGINE: &str = "benilla.pfui.tile_engine";

/// What asks a texture's file to repeat (`Wrap.cpp`'s `State`). A texture has one while a mode or
/// a tiled axis is on; without one the engine loads its file.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct WrapState {
    /// The wrap argument the engine passed for the held image.
    base: bool,
    /// The axes whose wrap mode repeats: across, down.
    mode: [bool; 2],
    /// The tiled axes: across, down.
    tile: [bool; 2],
}

impl WrapState {
    fn any(self) -> bool {
        self.mode != [false; 2] || self.tile != [false; 2]
    }

    fn repeats(self) -> bool {
        self.base || self.any()
    }
}

/// A wrap mode argument: `true` or "REPEAT" in any case repeats; nil, false and every other
/// string clamp.
pub(crate) fn repeats_arg(value: &Value) -> bool {
    match value {
        Value::String(s) => s.as_bytes().eq_ignore_ascii_case(b"REPEAT"),
        Value::Nil | Value::Boolean(false) => false,
        _ => true,
    }
}

/// The texture's state, made with the held image's wrap as the engine's own: without a state, the
/// engine loaded it (`Touch`).
fn touch(model: &mut Model, rh: RegionHandle) -> &mut WrapState {
    let base = model.region_data.get(&rh).is_some_and(|d| d.tex.wrap());
    model.wraps.entry(rh).or_insert(WrapState {
        base,
        ..WrapState::default()
    })
}

/// `SetTexture`'s modes, stored ahead of its load so the load takes them. A call without one makes
/// no state, so 1.12's own calls load as 1.12 loads them.
pub(crate) fn set_modes(model: &mut Model, rh: RegionHandle, repeat: [bool; 2]) {
    if repeat != [false; 2] || model.wraps.contains_key(&rh) {
        touch(model, rh).mode = repeat;
    }
}

/// `0x770200` for a texture with a state (`SetTexture_h`): its file loads with the wrap the state
/// asks for. The engine's early-out for the file already shown ignores the flag; here a file shown
/// with the other wrap is loaded again, keeping the shader slot as the early-out does. `None`
/// leaves the load to the engine: no state, or an empty name, its clear.
pub(crate) fn load(
    model: &mut Model,
    rh: RegionHandle,
    name: &str,
    wrap: bool,
) -> Option<FileLoad> {
    let mut next = *model.wraps.get(&rh)?;
    if name.is_empty() {
        return None;
    }
    next.base = wrap;
    let held = model
        .region_data
        .get(&rh)
        .is_some_and(|d| model.texels.holds_file(&d.tex, name));
    let verdict = if held {
        rewrap(model, rh, next.repeats());
        FileLoad::Loaded
    } else {
        let verdict = texture_name_verdict(model, name);
        apply_texture_name(model, rh, name, next.repeats(), verdict);
        verdict
    };
    if verdict != FileLoad::Failed {
        model.wraps.insert(rh, next);
    }
    Some(verdict)
}

/// The held file loaded again where it loaded with the other flag. The texture lets go of it
/// first, since a load of the file it shows keeps the flag (`0x770225`). A solid colour or a
/// generated image has no file to load.
fn rewrap(model: &mut Model, rh: RegionHandle, repeat: bool) {
    let Model {
        region_data,
        texels,
        ..
    } = &mut *model;
    let Some(data) = region_data.get_mut(&rh) else {
        return;
    };
    let Some(path) = data.tex.path().clone() else {
        return;
    };
    if data.tex.wrap() == repeat || !texels.holds_file(&data.tex, &path) {
        return;
    }
    let set = if repeat {
        TexSet::WrapFile(path)
    } else {
        TexSet::File(path)
    };
    texels.set(&mut data.tex, TexSet::None, |_| false);
    texels.set(&mut data.tex, set, |_| false);
    model.note_art(rh);
}

/// The image back in step with the state, and the state dropped once it asks for nothing beyond
/// the engine's own wrap (`Settle`).
pub(crate) fn settle(model: &mut Model, rh: RegionHandle) {
    let Some(state) = model.wraps.get(&rh).copied() else {
        return;
    };
    rewrap(model, rh, state.repeats());
    drop_idle(model, rh, state);
}

fn drop_idle(model: &mut Model, rh: RegionHandle, state: WrapState) {
    if !state.any() {
        model.wraps.remove(&rh);
    }
}

/// The wrap modes one XML node gives, an axis it does not name keeping its own, and the held file
/// loaded to match.
pub(crate) fn modes_from_xml(lua: &Lua, rh: RegionHandle, modes: [Option<bool>; 2]) {
    if modes == [None; 2] {
        return;
    }
    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
    let state = touch(&mut model, rh);
    for (held, mode) in state.mode.iter_mut().zip(modes) {
        *held = mode.unwrap_or(*held);
    }
    settle(&mut model, rh);
}

/// The axes `rh` tiles on.
pub(crate) fn tiled(lua: &Lua, rh: RegionHandle) -> [bool; 2] {
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    model.wraps.get(&rh).map_or([false; 2], |state| state.tile)
}

/// The coordinate `axis` (0 across, 1 down) of every corner that is not 0, set to `value`.
fn write_axis(coords: &mut TexCoords, axis: usize, value: f32) {
    let put = |c: &mut f32| {
        if *c != 0.0 {
            *c = value;
        }
    };
    match coords {
        TexCoords::Rect(edges) => edges[axis * 2..axis * 2 + 2].iter_mut().for_each(put),
        TexCoords::Corners(corners) => corners.iter_mut().map(|c| &mut c[axis]).for_each(put),
    }
}

/// The size an atlas on show repeats at, 0 on an axis it cannot repeat on; `None` for no atlas.
type AtlasRepeat = Option<[f32; 2]>;

/// `SetHorizTile`/`SetVertTile`: the tiled axes, and the held file loaded with the wrap they need;
/// an atlas on show keeps its image.
/// Deviation: an axis that stops tiling takes its coordinates back to 0 and 1; ClassicAPI leaves
/// the last repeat count in them, so the clamped image draws at its own size with its edge smeared
/// over the rest.
fn set_tiles(model: &mut Model, rh: RegionHandle, tile: [bool; 2], atlas: AtlasRepeat) {
    let was = model.wraps.get(&rh).map_or([false; 2], |state| state.tile);
    if was == tile {
        return;
    }
    let state = touch(model, rh);
    state.tile = tile;
    let state = *state;
    if let Some(coords) = model
        .region_data
        .get_mut(&rh)
        .and_then(|d| d.tex_coords.as_mut())
    {
        for axis in 0..2 {
            let counted = atlas.is_none_or(|repeat| repeat[axis] > 0.0);
            if was[axis] && !tile[axis] && counted {
                write_axis(coords, axis, 1.0);
            }
        }
    }
    if atlas.is_some() {
        drop_idle(model, rh, state);
    } else {
        settle(model, rh);
    }
}

/// A tiled texture's repeat counts, written into its coordinates (`Apply`): on a tiled axis every
/// coordinate that is not 0 becomes the texture's length over the image's, both in script units. A
/// line repeats along its length and down its thickness; an atlas at its own size, and on an axis
/// it cannot repeat on its coordinates stay on its rect. A texture whose coordinates size its rect
/// is not counted.
fn count(model: &mut Model, rh: RegionHandle, size: [f32; 2], atlas: AtlasRepeat) {
    let Some(state) = model.wraps.get(&rh).copied() else {
        return;
    };
    let Some(data) = model.region_data.get(&rh) else {
        return;
    };
    if data.tex_coord_modifies_rect {
        return;
    }
    let Some(image) = atlas.or_else(|| {
        let path = data.tex.path().as_ref()?;
        let (w, h) = model.texture_size_probe.as_ref()?(path)?;
        Some([w as f32, h as f32])
    }) else {
        return;
    };
    let size = data
        .shape
        .as_deref()
        .and_then(|shape| Some([size[0].hypot(size[1]), shape.line?.thickness]))
        .unwrap_or(size);
    let mut coords = data
        .tex_coords
        .unwrap_or(TexCoords::Rect([0.0, 1.0, 0.0, 1.0]));
    for axis in 0..2 {
        if state.tile[axis] && image[axis] > 0.0 && size[axis] > 0.0 {
            write_axis(&mut coords, axis, size[axis] / image[axis]);
        }
    }
    if let Some(data) = model.region_data.get_mut(&rh) {
        data.tex_coords = Some(coords);
    }
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let engine = lua.create_table()?;
    engine.set(
        "tile",
        lua.create_function(
            |lua, (texture, across, down, aw, ah): (Table, bool, bool, Option<f32>, Option<f32>)| {
                let rh = region_handle_of(lua, &texture)?;
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                let atlas = aw.zip(ah).map(|(w, h)| [w, h]);
                set_tiles(&mut model, rh, [across, down], atlas);
                Ok(())
            },
        )?,
    )?;
    engine.set(
        "count",
        lua.create_function(
            |lua, (texture, w, h, aw, ah): (Table, f32, f32, Option<f32>, Option<f32>)| {
                let rh = region_handle_of(lua, &texture)?;
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                count(&mut model, rh, [w, h], aw.zip(ah).map(|(w, h)| [w, h]));
                Ok(())
            },
        )?,
    )?;
    lua.set_named_registry_value(TILE_ENGINE, engine)
}
