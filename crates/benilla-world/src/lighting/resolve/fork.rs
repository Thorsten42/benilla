//! tortoise: the fork's own steps of the light resolve. The reference's resolve
//! ([`super::update_time_lighting`]) stays as upstream has it and calls in here by one line a
//! step: a player's own light tables, the fog pair under a far view and for a ghost, the low sun
//! under the mist, a strike of lightning, and the darker night under Lamp Light. With the fork's
//! settings off every step hands back what the reference had.

use benilla_farview::ring;
use benilla_formats::{Chain, LightCatalog};
use bevy::prelude::*;

use super::{daynight, hsv_value_scale};
use crate::lighting::{OwnLightTables, WowLighting};
use crate::view::ViewDistance;

/// A player's own tables beside the game's; a folder that does not read is named in the log and
/// leaves the game's alone.
pub(super) fn light_tables(chain: &mut Chain, own: &OwnLightTables) -> Option<LightCatalog> {
    let folder = own.0.as_deref()?;
    match LightCatalog::load_over(chain, folder) {
        Ok(Some(cat)) => {
            info!("light tables: {}", folder.display());
            Some(cat)
        }
        Ok(None) => None,
        Err(e) => {
            warn!("light tables {}: {e:#}", folder.display());
            None
        }
    }
}

/// The scene fog's pair ([`super::scene_fog`], the reference's) with the fork's two cases before
/// it. With a far view open (`horizon`, its distance) the pair is `benilla_farview`'s haze ramp,
/// because the ground goes on past `farclip` then.
///
/// A ghost keeps the reference's pair under both, and without the `fogDistance` multiplier: the
/// death profile's near fog is the look of being dead, a bright veil between the nearest trees,
/// and pushed away the world of the dead reads as a grey day. `$WOW_GHOST_FOG=0` stretches it
/// like the living's, for a comparison.
pub(super) fn scene_fog(
    fog_end_raw: f32,
    fog_start_frac: f32,
    view: &ViewDistance,
    horizon: Option<f32>,
    ghost: bool,
) -> (f32, f32) {
    static GHOST_OWN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let own = ghost
        && *GHOST_OWN.get_or_init(|| std::env::var("WOW_GHOST_FOG").map_or(true, |v| v != "0"));
    if own {
        let end = fog_end_raw.min(view.farclip);
        return (fog_start_frac * end, end);
    }
    if let Some(horizon) = horizon {
        let knee = ring::haze_knee(horizon, view.farclip);
        return ring::far_fog(fog_end_raw, fog_start_frac, view.fog, knee);
    }
    super::scene_fog(fog_end_raw, fog_start_frac, view)
}

/// Where the sunlight comes from: under the mist the evening's light comes from the sun one
/// sees, without it from the reference's.
pub(super) fn sun_direction(minute: f32, view: &ViewDistance) -> Vec3 {
    if view.mist > 0.0 {
        daynight::low_sun_direction(minute, view.mist)
    } else {
        daynight::sun_direction(minute)
    }
}

/// Under the mist the sky, the clouds and the scene's fog lose their pink and violet as the mist
/// itself does ([`benilla_farview::air::greyed`]), so that all of the air has one hue. The world
/// of the dead keeps its own.
fn grey_air(resolved: &mut WowLighting, share: f32) {
    let grey = |c: &mut [f32; 3]| *c = benilla_farview::air::greyed(*c, share);
    grey(&mut resolved.fog_color);
    resolved.sky.iter_mut().for_each(grey);
    resolved.cloud_colors.iter_mut().for_each(grey);
}

/// The last step of the resolve: under the mist the air turns grey ([`grey_air`]), a strike of lightning lights the frame (without the `thunder`
/// CVar there is none), and with Lamp Light on the night's own light comes down, so that the
/// lamps carry the picture (`$WOW_LAMP_NIGHT=<0..1>`, the share taken off at deep night and full
/// Lamp Light; 0 keeps the night as it is). `sun_height` is the celestial sun's.
///
/// Deviation (tortoise, a darker night under Lamp Light): 1.12.1 lights the night by its
/// ambient and moon colours alone and has no lamps that light the ground, because with lamps
/// lighting the ground at the reference's night brightness they hardly show.
pub(super) fn finish(
    resolved: &mut WowLighting,
    view: &ViewDistance,
    thunder: Option<&crate::weather::Thunder>,
    sun_height: f32,
    ghost: bool,
) {
    if view.mist > 0.0 && !ghost {
        grey_air(resolved, view.mist);
    }
    if let Some(flash) = thunder.map(|t| t.flash).filter(|f| *f > 0.0) {
        crate::weather::lit(resolved, flash);
    }
    resolved.body_lift = view.lamp_light.clamp(0.0, 1.0);
    // A cave without a day has no night either.
    if view.lamp_light > 0.0 && !resolved.dayless {
        static DIM: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
        let dim = *DIM.get_or_init(|| {
            std::env::var("WOW_LAMP_NIGHT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(LAMP_NIGHT_DIM)
        });
        let keep = lamp_night_keep(view.lamp_light, sun_height, dim);
        resolved.ambient = hsv_value_scale(resolved.ambient, keep);
        resolved.diffuse = hsv_value_scale(resolved.diffuse, keep);
    }
}

/// The share of the night's own light that Lamp Light takes off at deep night, at a setting of 1
/// or more.
const LAMP_NIGHT_DIM: f32 = 0.35;

/// What is left of the night's ambient and moon light under Lamp Light: all of it by day, and
/// `1 - dim` at deep night with the setting at 1 or more; a lower setting takes less.
fn lamp_night_keep(lamp_light: f32, sun_height: f32, dim: f32) -> f32 {
    let t = ((0.05 - sun_height) / 0.17).clamp(0.0, 1.0);
    let night = t * t * (3.0 - 2.0 * t);
    1.0 - dim.clamp(0.0, 1.0) * lamp_light.clamp(0.0, 1.0) * night
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(farclip: f32, fog: f32) -> ViewDistance {
        ViewDistance {
            farclip,
            nearclip: 0.1,
            environment: 1.0,
            fog,
            own: crate::view::own::OwnView::classic(),
        }
    }

    /// `0x6cee30`: the zone's end capped at `farclip`, the start its fraction, sign kept.
    #[test]
    fn the_scene_fog_is_the_references_without_a_far_view() {
        for (end, frac, farclip, want) in [
            (500.0, 0.25, 777.0, (125.0, 500.0)),
            (500.0, 0.25, 350.0, (87.5, 350.0)),
            (278.0, -0.5, 777.0, (-139.0, 278.0)),
        ] {
            assert_eq!(scene_fog(end, frac, &view(farclip, 1.0), None, false), want);
        }
        assert_eq!(
            scene_fog(200.0, 0.5, &view(777.0, 2.0), None, false),
            (200.0, 400.0)
        );
    }

    /// tortoise: a ghost's fog is the reference's pair, whatever the fog setting and the far view
    /// make of the living's.
    #[test]
    fn a_ghost_keeps_the_death_profiles_own_fog() {
        let reference = scene_fog(200.0, 0.5, &view(777.0, 1.0), None, false);
        for (fog, horizon) in [(1.0, None), (3.75, None), (3.75, Some(8000.0))] {
            let ghost = scene_fog(200.0, 0.5, &view(777.0, fog), horizon, true);
            assert_eq!(ghost, reference, "{fog} {horizon:?}");
        }
    }

    /// With a far view the ground at the wall is never fogged out, however short the view, and the
    /// player's multiplier still clears the air.
    #[test]
    fn a_far_view_leaves_ground_to_see_at_the_wall() {
        for farclip in [177.0, 777.0, 1277.0] {
            let at_wall = |fog| {
                let (start, end) = scene_fog(417.0, 0.0, &view(farclip, fog), Some(6000.0), false);
                (end - farclip) / (end - start)
            };
            assert!(at_wall(1.0) > 0.49, "{farclip}: {}", at_wall(1.0));
            assert!(at_wall(4.0) > at_wall(1.0));
        }
        let (start, end) = scene_fog(417.0, -0.5, &view(777.0, 1.0), Some(6000.0), false);
        assert_eq!(start, -0.5 * end);
    }

    /// A body over a dark floor is lit more under Lamp Light, one over a light floor as before,
    /// brighter floors stay the brighter ones, and without it every floor lights as it did.
    #[test]
    fn a_dark_floor_lights_a_body_less_darkly_under_lamp_light() {
        let mut light = WowLighting::default();
        let (path, pillar) = ([0.23, 0.31, 0.376], [0.086, 0.168, 0.176]);
        for floor in [path, pillar, [0.0; 3]] {
            assert_eq!(light.body_ambient(floor), floor);
        }
        light.body_lift = 1.0;
        assert_eq!(light.body_ambient(path), path);
        let lifted = light.body_ambient(pillar);
        assert!(
            lifted[2] > 1.4 * pillar[2] && lifted[2] < path[2],
            "{lifted:?}"
        );
        let mut last = 0.0;
        for step in 0..=20 {
            let top = light.body_ambient([step as f32 / 50.0; 3])[0];
            assert!(top > last, "{step}: {top} after {last}");
            last = top;
        }
    }

    #[test]
    fn lamp_light_darkens_the_night_and_leaves_the_day() {
        assert_eq!(lamp_night_keep(2.0, 0.6, LAMP_NIGHT_DIM), 1.0);
        assert_eq!(lamp_night_keep(0.0, -0.6, LAMP_NIGHT_DIM), 1.0);
        assert!((lamp_night_keep(2.0, -0.6, LAMP_NIGHT_DIM) - (1.0 - LAMP_NIGHT_DIM)).abs() < 1e-6);
        let half = lamp_night_keep(0.5, -0.6, LAMP_NIGHT_DIM);
        assert!(half > 1.0 - LAMP_NIGHT_DIM && half < 1.0);
    }
}
