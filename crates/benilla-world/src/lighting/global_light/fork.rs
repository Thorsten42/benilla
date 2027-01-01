//! tortoise: what the fork's own features put into the light pack. The reference's pack
//! ([`super::build_light_data`]) stays as upstream has it and calls [`OwnPack::pack`] once, last;
//! every lane written here is one the reference leaves free, and every one is 0 with the fork's
//! settings off:
//!   5.z the far view's distance, 0 for none, for its own shaders ·
//!   12.w the moment a fire's light wavers at (`lampLight`) ·
//!   19.z the `cliffDetail` switch, the terrain shader's · 19.w the `waterDetail` strength ·
//!   20.yzw the sky a little under its zenith, which the water mirrors ·
//!   the mist's rows, the mirrored view's behind them, and the wind's in the ground cover, behind
//!   the point table.
//! The lamps' region, the halos, the sunbeams' frame and the water's picture of the scene are made
//! in the same call: they read what the pack reads, and a system of their own would bring new
//! orders between systems.

use benilla_farview::air;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::render::extract_resource::ExtractResourcePlugin;
use bevy::render::{Render, RenderApp, RenderSystems};

use super::LightStd430;
use crate::dev_state::DebugState;
use crate::lighting::{brought, lamps, WowLighting};
use crate::view::ViewDistance;

/// The yards round the eye in which lava is lamps (`lampLight`): a lake of it is hundreds.
const LAVA_REACH: f32 = 240.0;

/// The fork's resources of the pack and the lamps' upload.
pub(super) fn register(app: &mut App) {
    // `$WOW_LAMP_TABLE` names a lamp table for the session.
    if let Some(path) = std::env::var_os("WOW_LAMP_TABLE") {
        app.insert_resource(lamps::LampTable::read(std::path::Path::new(&path)));
    }
    // The lamps round the eye, made anew by the light pack when the eye comes into another cell.
    app.init_resource::<lamps::LampTable>()
        .init_resource::<lamps::LampRows>()
        .add_plugins(ExtractResourcePlugin::<lamps::LampRows>::default());
    // A headless build has no render app.
    if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
        render_app.add_systems(
            Render,
            lamps::upload_lamps.in_set(RenderSystems::PrepareResources),
        );
    }
}

/// What the fork's part of the pack reads and writes. Every member is optional or empty in a test
/// app that packs the light alone.
#[derive(SystemParam)]
pub(super) struct OwnPack<'w, 's> {
    horizon: Option<Res<'w, crate::far_view::Horizon>>,
    mist: Option<Res<'w, crate::mist::Mist>>,
    breeze: Option<Res<'w, crate::breeze::Breeze>>,
    lamps: lamps::LampWork<'w, 's>,
    /// The models' and the buildings' own lights, lamps under `lampLight` while they stand still.
    lights: Query<'w, 's, brought::OwnLight>,
    /// The fires whose models carry no light, lamps too.
    flames: Query<
        'w,
        's,
        (
            Entity,
            &'static crate::lighting::Flame,
            &'static GlobalTransform,
            Option<&'static crate::lighting::FlameGate>,
        ),
    >,
    /// What the models of gated fires play.
    hosts: Query<
        'w,
        's,
        (
            &'static AnimationPlayer,
            &'static benilla_assets::ModelAnimations,
        ),
    >,
    brought: Local<'s, brought::Brought>,
    /// The sunbeams' frame.
    shafts: Option<ResMut<'w, crate::sun_shafts::SunShaftsFrame>>,
    /// The drawn shadows' frame.
    shades: Option<ResMut<'w, crate::shades::ShadesFrame>>,
    /// Whether the water reads its picture of the scene.
    water_scene: Option<ResMut<'w, crate::water_scene::WaterSceneFrame>>,
    /// The view the water mirrors.
    mirror: Option<Res<'w, crate::water_mirror::WaterMirror>>,
}

impl OwnPack<'_, '_> {
    /// Fills the fork's lanes of `fresh` and hands the lamps, the halos, the sunbeams and the
    /// water their frame: `eye` is the world camera's place, `seconds` the session's clock.
    #[allow(clippy::type_complexity)]
    pub(super) fn pack(
        &mut self,
        fresh: &mut LightStd430,
        (l, view, debug): (&WowLighting, &ViewDistance, &DebugState),
        eye: Option<Vec3>,
        seconds: f64,
    ) {
        let cam_pos = eye.unwrap_or(Vec3::ZERO);
        let air = self.mist.as_ref().and_then(|mist| mist.air());
        let horizon = self.horizon.as_ref().and_then(|h| h.distance());
        fresh.rows[5][2] = horizon.unwrap_or(0.0);
        fresh.rows[19][2] = f32::from(u8::from(view.cliff_detail));
        // 0 is the reference.
        fresh.rows[19][3] = view.water_detail;
        fresh.rows[20][1..].copy_from_slice(&l.sky[1][..3]);
        // With Lamp Light on, the lights that stand still are lamps too: a building's own, all of
        // them in reach, whether their rooms are drawn or not, or turning the head would make the
        // region anew; the models' in the open; fires and lava.
        if view.lamp_light > 0.0 {
            let lava = &self.lamps;
            let brought = self.brought.gather(
                cam_pos,
                seconds,
                self.lights.iter(),
                self.flames
                    .iter()
                    .filter(|(.., gate)| gate.is_none_or(|g| g.open(&self.hosts)))
                    .map(|(entity, flame, place, _)| (entity, flame, place)),
                (lava.lava_sheets(), || lava.lava(cam_pos, LAVA_REACH)),
            );
            self.lamps.resolve(view.lamp_light, eye, brought);
            self.brought.mark(&mut fresh.points);
        } else {
            self.brought.forget();
            self.lamps.resolve(0.0, eye, &[]);
        }
        // The moment a fire's light wavers at; 0 without lamps.
        let waver_clock = self.lamps.clock(seconds);
        fresh.rows[12][3] = waver_clock;
        self.lamps.halo(
            crate::lamp_halos::LampHalosFrame::of(
                view.lamp_light,
                l,
                crate::lamp_halos::mist_per_yard(air),
                waver_clock,
            ),
            air,
            cam_pos,
            // Those that stand are lamps already, of the region above.
            self.brought.moving().iter().copied(),
        );
        if let Some(shafts) = self.shafts.as_mut() {
            let frame = crate::sun_shafts::SunShaftsFrame::of(l, view.sun_shafts);
            if **shafts != frame {
                **shafts = frame;
            }
        }
        if let Some(shades) = self.shades.as_mut() {
            let frame = match eye {
                Some(eye) => crate::shades::ShadesFrame::of(
                    view.shadows,
                    eye,
                    Vec3::from_slice(&fresh.rows[2][..3]),
                    crate::shades::sun(l.celestial_dir.normalize_or_zero().y, l.storm_bcc),
                ),
                None => crate::shades::ShadesFrame::default(),
            };
            if **shades != frame {
                **shades = frame;
            }
            fresh.shade = frame.rows();
        }
        if let Some(scene) = self.water_scene.as_mut() {
            let frame = crate::water_scene::WaterSceneFrame {
                on: view.water_detail > 0.0,
            };
            if **scene != frame {
                **scene = frame;
            }
        }
        fresh.mist = match air {
            Some(air) if !debug.lighting.disable_fog => air.rows(cam_pos.to_array()),
            _ => [[0.0; 4]; air::ROWS],
        };
        // Whether there is mist or not: the water reads it too.
        fresh.mist[air::MIRROR_ROW] = self.mirror.as_ref().map_or([0.0; 4], |m| m.row());
        fresh.breeze = self
            .breeze
            .as_ref()
            .map_or([[0.0; 4]; crate::breeze::ROWS], |b| b.rows(view.grass_wind));
    }
}

#[cfg(test)]
mod tests {
    use super::super::{build_light_data, WowLightData};
    use super::*;

    /// The `cliffDetail` switch rides on row 19 `.z`, and off it leaves the row as the interior
    /// fog alone had it.
    #[test]
    fn the_cliff_switch_packs_on_the_interior_fog_row() {
        for on in [false, true] {
            let mut app = App::new();
            app.init_resource::<WowLighting>()
                .init_resource::<DebugState>()
                .init_resource::<ViewDistance>()
                .init_resource::<WowLightData>()
                .init_resource::<Time>()
                .add_systems(Update, build_light_data);
            app.world_mut().resource_mut::<ViewDistance>().cliff_detail = on;
            app.update();
            let light = app.world().resource::<WowLighting>();
            let want = [
                light.wmo_fog_start,
                light.wmo_fog_end,
                if on { 1.0 } else { 0.0 },
                0.0,
            ];
            assert_eq!(app.world().resource::<WowLightData>().0.rows[19], want);
        }
    }
}
