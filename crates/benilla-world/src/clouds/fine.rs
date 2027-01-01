//! tortoise: finer shapes and the evening's colours for the sky's own clouds, drawn with the seas
//! of cloud round the peaks (`cloudBanks`).
//!
//! Deviation (tortoise, so the two belong to one sky): the reference's sheet has 128 texels for the
//! whole sky, a soft blur beside a cloud with an edge. Where it lies and how thick it is stays its
//! own, and so does the glare's share of it; the dome's shader only breaks its edge and its body up
//! into heaps, lights them from the glow's side, and at sundown gives them the colours of
//! [`Evening`]. With the setting off the shader returns the texel as it is.

use bevy::prelude::*;
use bevy::render::render_resource::ShaderType;

use benilla_assets::{quant255, quantize};

use super::{layer, CloudCoverage};
use crate::lighting::{Evening, WowLighting};
use crate::view::ViewDistance;

/// `cloud.wesl`'s uniform; all nought is the reference.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub(crate) struct Fine {
    /// rgb = the side to the light at this hour, w = how far the hour has come to it.
    lit: Vec4,
    /// rgb = the shade, w = 1 with the finer shapes on.
    shade: Vec4,
    /// xy = how far the wind has carried the sheet, in its own width; zw = the way to the light
    /// across it.
    wind: Vec4,
}

/// How far the kernel carries its broadest heaps in a second, in sheets: one phase a wrap of four
/// bands at 10 Hz, a sixteenth of a texel each.
const DRIFT: f32 = 1.0 / (0.4 * 16.0 * 128.0);
/// The seconds between two steps of the drift, the kernel's own cadence.
const STEP: f32 = 0.1;

/// Hands the dome's shader what it needs. With the setting off it is written once.
pub(super) fn set_fine(
    view: Res<ViewDistance>,
    light: Res<WowLighting>,
    time: Res<Time>,
    clouds: Res<CloudCoverage>,
    layer: Option<Res<layer::CloudLayer>>,
    mut materials: ResMut<Assets<layer::CloudMaterial>>,
    mut blown: Local<f32>,
) {
    let Some(layer) = layer else {
        return;
    };
    let want = if view.cloud_banks {
        if !clouds.frozen {
            *blown += time.delta_secs();
        }
        let evening = Evening::of(&light);
        let to = Vec2::new(light.cloud_glow_dir.x, light.cloud_glow_dir.z).normalize_or_zero();
        Fine {
            lit: Vec3::from(quant255(evening.lit)).extend(quantize(evening.much, 255.0)),
            shade: Vec3::from(quant255(evening.shade)).extend(1.0),
            wind: Vec4::new(
                (*blown / STEP).floor() * STEP * DRIFT,
                0.0,
                quantize(to.x, 255.0),
                quantize(to.y, 255.0),
            ),
        }
    } else {
        Fine::default()
    };
    benilla_assets::write_gated(
        &mut materials,
        &layer.material,
        |m| m.extension.fine != want,
        |m| m.extension.fine = want,
    );
}
