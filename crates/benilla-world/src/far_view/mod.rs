//! tortoise: the far view. 1.12 ends the drawn world at `farclip` and shows the coarse `.wdl` hull
//! past it in the flat fog colour ([`crate::wdl`]). With the `horizonDistance` CVar above 0 that
//! band is terrain instead, lit, coloured and fogged like the ground it continues, reduced from
//! the map's own ADT tiles (`benilla_farview`), and on it stand the map's largest models and
//! buildings, its landmarks. At 0, the default, none of this runs.
//!
//! Deviation (tortoise): the reference has no such view, because its horizon is that hull alone.

mod objects;
mod stream;
mod workers;

use bevy::prelude::*;
use bevy::render::renderer::RenderDevice;

use benilla_assets::materials::{
    ask_for_depth_promises, FarObjectMaterial, FarTileMaterial, FarWaterMaterial,
};
use benilla_assets::WdtIndex;
use benilla_farview::ring::RING_MARGIN;

use crate::schedule::WorldLive;
use crate::terrain_stream::TerrainStreamer;
use crate::view::{ViewDistance, CAM_FAR};

/// How far past `farclip` the horizon must lie for the far view to open: nearer, the hull does.
const LEAST_BAND: f32 = 500.0;

/// The fewest tiles of a map with a far view: the continents and the large outdoor maps. A
/// dungeon or a battleground is walled in by its own terrain.
const LEAST_TILES: usize = 100;

/// Decides each frame whether a far view is open ([`Horizon`]) and keeps its tiles around the view.
pub(crate) struct FarViewPlugin;

impl Plugin for FarViewPlugin {
    fn build(&self, app: &mut App) {
        // `First`, so every reader of a frame has one answer; a `horizonDistance` write shows on
        // the next frame.
        app.add_plugins(MaterialPlugin::<FarTileMaterial>::default())
            .add_plugins(MaterialPlugin::<FarWaterMaterial>::default())
            .add_plugins(MaterialPlugin::<FarObjectMaterial>::default())
            .init_resource::<Horizon>()
            .add_systems(First, decide_horizon);
        stream::add(app);
    }

    fn finish(&self, app: &mut App) {
        if let Some(device) = app.world().get_resource::<RenderDevice>() {
            ask_for_depth_promises(device);
        }
    }
}

/// The open far view's distance, yards: where a zone with a 500 yd fog is fogged out. `None`
/// while there is no far view, the reference's rendering.
#[derive(Resource, Default, Clone, Copy, PartialEq, Debug)]
pub struct Horizon(Option<f32>);

impl Horizon {
    pub(crate) fn distance(self) -> Option<f32> {
        self.0
    }

    /// How far tiles are drawn: past the fog's end they are the skyline.
    pub(crate) fn reach(self) -> Option<f32> {
        self.0.map(|d| d + RING_MARGIN)
    }

    /// The world camera's far plane, past the farthest tile.
    pub(crate) fn camera_far(self) -> f32 {
        self.reach().map_or(CAM_FAR, |r| CAM_FAR.max(r + 500.0))
    }

    /// The far view `horizon` asks for on a map of `tiles` tiles with the detailed world drawn to
    /// `farclip`.
    fn decide(horizon: f32, farclip: f32, tiles: usize) -> Self {
        Self((horizon > farclip + LEAST_BAND && tiles > LEAST_TILES).then_some(horizon))
    }
}

fn decide_horizon(
    view: Res<ViewDistance>,
    live: Res<WorldLive>,
    streamer: Option<Res<TerrainStreamer>>,
    wdts: Option<Res<Assets<WdtIndex>>>,
    mut counted: Local<Option<(AssetId<WdtIndex>, usize)>>,
    mut horizon: ResMut<Horizon>,
) {
    let mut want = Horizon(None);
    if live.0 && view.horizon > 0.0 {
        let map = streamer
            .as_ref()
            .and_then(|s| s.wdt())
            .zip(wdts.as_ref())
            .and_then(|(h, wdts)| Some((h.id(), wdts.get(h)?)));
        if let Some((id, wdt)) = map {
            let tiles = match *counted {
                Some((of, n)) if of == id => n,
                _ => wdt.tiles().count(),
            };
            *counted = Some((id, tiles));
            want = Horizon::decide(view.horizon, view.farclip, tiles);
        }
    }
    horizon.set_if_neq(want);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_far_view_opens_past_the_wall_on_a_large_map_alone() {
        assert_eq!(
            Horizon::decide(6000.0, 1277.0, 687).distance(),
            Some(6000.0)
        );
        assert_eq!(Horizon::decide(0.0, 350.0, 687), Horizon(None));
        assert_eq!(Horizon::decide(1000.0, 777.0, 687), Horizon(None));
        assert_eq!(Horizon::decide(6000.0, 777.0, 30), Horizon(None));
    }

    /// Without a far view the camera keeps the far plane every other rendering was tuned with.
    #[test]
    fn the_far_plane_moves_only_with_a_far_view() {
        assert_eq!(Horizon(None).camera_far(), CAM_FAR);
        assert_eq!(Horizon(Some(6000.0)).camera_far(), 8500.0);
        assert_eq!(Horizon(Some(1000.0)).camera_far(), 3500.0);
    }
}
