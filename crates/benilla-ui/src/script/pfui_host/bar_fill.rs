//! ClassicAPI's status bar fill, as 4.3.4 lays it out: the bar texture's rect is the filled part of
//! the bar, from the start edge, from the far edge when reversed (`SetReverseFill`, or the Reverse
//! style), or centred (the Center style, which also shows the middle of the image); the
//! coordinates show the matching part of the image, turned a quarter with `SetRotatesTexture`. A
//! tiled bar texture keeps its coordinates. StandardNoRangeFill draws full a bar whose range is
//! under 0.001 or whose timer is zero long.
//!
//! The rect is the layout cut ([`crate::script::types::RegionData::fill_cut`]) as fractions of the
//! texture's resolved rect, so a region anchored to the bar texture rides the fill, and the
//! extract draws the cut rect without 1.12's crop.
//!
//! Deviation: a StandardNoRangeFill bar whose minimum and maximum are both 0 is empty, where the
//! DLL's code draws it full, because its documentation has it empty, as the later clients draw it.
//!
//! Follows ClassicAPI's `statusbar/Fill.cpp`.

use mlua::{Lua, Table};

use crate::script::object::frame_handle_of;
use crate::script::{Model, TexCoords};
use crate::widget::{FillMode, FrameHandle, KindState};

/// The fill's `[x0, x1, y0, y1]` span, fractions of the bar from its bottom-left, and the image's
/// coordinates shown there, for fill fraction `v` (4.3.4's `OnLayerUpdate`).
fn layout(v: f32, mode: FillMode, vertical: bool) -> ([f32; 4], TexCoords) {
    let (mut s0, mut s1, mut t0, mut t1) = (0.0, v, 0.0, v);
    if mode.style == FillMode::CENTER {
        s0 = (1.0 - v) * 0.5;
        t0 = s0;
        s1 = (1.0 + v) * 0.5;
        t1 = s1;
    } else if mode.reverse || mode.style == FillMode::REVERSE {
        s0 = 1.0 - v;
        s1 = 1.0;
    }
    // Corners are stored `[TL, TR, BR, BL]`, that is UL, UR, LR, LL.
    if vertical {
        let coords = if mode.rotates {
            TexCoords::Corners([[t1, 0.0], [t1, 1.0], [t0, 1.0], [t0, 0.0]])
        } else {
            TexCoords::Rect([0.0, 1.0, 1.0 - t1, 1.0 - t0])
        };
        ([0.0, 1.0, s0, s1], coords)
    } else {
        let coords = if mode.rotates {
            TexCoords::Corners([
                [0.0, 1.0 - t0],
                [0.0, 1.0 - t1],
                [1.0, 1.0 - t1],
                [1.0, 1.0 - t0],
            ])
        } else {
            TexCoords::Rect([t0, t1, 0.0, 1.0])
        };
        ([s0, s1, 0.0, 1.0], coords)
    }
}

/// The image's full coordinates, turned a quarter or not (4.3.4's `SetRotatesTexture`).
fn full_coords(rotates: bool) -> TexCoords {
    if rotates {
        TexCoords::Corners([[1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]])
    } else {
        TexCoords::Rect([0.0, 1.0, 0.0, 1.0])
    }
}

/// The bar's update in place of 1.12's crop (`Update_h`): a marked fill lays the bar texture out.
pub(crate) fn update(model: &mut Model, h: FrameHandle) {
    let Some(KindState::StatusBar(sb)) = model.arena.frame_mut(h).map(|f| &mut f.kind_state) else {
        return;
    };
    let (Some(bar), Some(v)) = (sb.bar, sb.take_fill_fraction()) else {
        return;
    };
    let (span, coords) = layout(v, sb.fill_mode(), sb.vertical());
    let data = model.region_data.entry(bar).or_default();
    if !data.tex.wrap() {
        data.tex_coords = Some(coords);
    }
    if data.fill_cut != Some(span) {
        data.fill_cut = Some(span);
        model.invalidate_region(bar, true);
    }
}

/// `SetReverseFill`, `SetRotatesTexture` and `SetFillStyle` on bar `this`: the modes stored, the
/// fill laid out again at the next update. A change of the turn sets the full coordinates at
/// once and takes the texture off the crop, so a bar with no value yet shows its image turned.
pub fn set_mode(lua: &Lua, this: &Table, mode: FillMode) -> mlua::Result<()> {
    let h = frame_handle_of(lua, this)?;
    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
    let Some(KindState::StatusBar(sb)) = model.arena.frame_mut(h).map(|f| &mut f.kind_state) else {
        return Err(mlua::Error::runtime(crate::script::object::ERR_WRONG_TYPE));
    };
    let turned = sb.fill_mode().rotates != mode.rotates;
    sb.set_fill_mode(mode);
    let bar = sb.bar;
    if let (true, Some(bar)) = (turned, bar) {
        let data = model.region_data.entry(bar).or_default();
        data.tex_coords = Some(full_coords(mode.rotates));
        if data.fill_cut.is_none() {
            data.fill_cut = Some([0.0, 1.0, 0.0, 1.0]);
            model.invalidate_region(bar, true);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reversed_bar_fills_from_its_far_edge_with_the_start_of_its_image() {
        let mode = FillMode {
            reverse: true,
            ..FillMode::default()
        };
        let (span, coords) = layout(0.25, mode, false);
        assert_eq!(span, [0.75, 1.0, 0.0, 1.0]);
        assert_eq!(coords, TexCoords::Rect([0.0, 0.25, 0.0, 1.0]));
    }

    #[test]
    fn a_centred_bar_shows_the_middle_of_its_image_in_the_middle() {
        let mode = FillMode {
            style: FillMode::CENTER,
            ..FillMode::default()
        };
        let (span, coords) = layout(0.5, mode, false);
        assert_eq!(span, [0.25, 0.75, 0.0, 1.0]);
        assert_eq!(coords, TexCoords::Rect([0.25, 0.75, 0.0, 1.0]));
    }

    #[test]
    fn a_vertical_bar_fills_from_the_bottom_with_the_bottom_of_its_image() {
        let (span, coords) = layout(0.25, FillMode::default(), true);
        assert_eq!(span, [0.0, 1.0, 0.0, 0.25]);
        assert_eq!(coords, TexCoords::Rect([0.0, 1.0, 0.75, 1.0]));
    }

    #[test]
    fn a_turned_vertical_bar_maps_the_image_across_its_height() {
        let mode = FillMode {
            rotates: true,
            ..FillMode::default()
        };
        let (_, coords) = layout(0.5, mode, true);
        assert_eq!(
            coords,
            TexCoords::Corners([[0.5, 0.0], [0.5, 1.0], [0.0, 1.0], [0.0, 0.0]])
        );
    }
}
