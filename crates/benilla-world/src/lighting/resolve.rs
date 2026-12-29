//! The per-frame time-of-day resolve: `Light.dbc` sampled at the player's body for the game clock
//! (the server's, a debug scrub, or the noon fallback) into [`super::WowLighting`], with the scene
//! fog, the camera-in-WMO interior-fog crossfade and the startup seed.

use bevy::prelude::*;

use crate::dev_state::DebugState;
use crate::terrain_stream::SPAWN_XY;
use crate::view::WorldCamera;
use crate::world_map::CurrentMap;
use benilla_assets::coords::bevy_to_wow;
use benilla_assets::{LockRecover, WorldAssets};
use benilla_farview::ring;
use benilla_formats::{Atmosphere, LightCatalog};

use super::{
    daynight, quantize_glow, ClockSource, GameClock, LightSampler, OwnLightTables, WowLighting,
};

/// The scene-fog stage (`0x6cee30`): the pushed pair `end = min(zone end, farclip)` and
/// `start = frac × end`, unclamped. The storm's negative fraction (Elwynn −0.5) floors the near
/// field at `1 − 1/(1−frac)`, about 33% fog at the eye: the constant storm veil.
///
/// Deviation (tortoise, the `fogDistance` CVar): the zone end is first multiplied by
/// `view.fog`, 1 by default, which is the reference's pair. With a far view open (`horizon`, its
/// distance) the pair is `benilla_farview`'s haze ramp instead, because the ground goes on past
/// `farclip` then.
///
/// A ghost keeps the reference's pair under both: the death profile's near fog is the look of
/// being dead, a bright veil between the nearest trees, and pushed away the world of the dead
/// reads as a grey day. `$WOW_GHOST_FOG=0` stretches it like the living's, for a comparison.
fn scene_fog(
    fog_end_raw: f32,
    fog_start_frac: f32,
    view: &crate::view::ViewDistance,
    horizon: Option<f32>,
    ghost: bool,
) -> (f32, f32) {
    static GHOST_OWN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let own = ghost
        && *GHOST_OWN.get_or_init(|| std::env::var("WOW_GHOST_FOG").map_or(true, |v| v != "0"));
    if let (Some(horizon), false) = (horizon, own) {
        let knee = ring::haze_knee(horizon, view.farclip);
        return ring::far_fog(fog_end_raw, fog_start_frac, view.fog, knee);
    }
    let scale = if own { 1.0 } else { view.fog };
    let end = (fog_end_raw * scale).min(view.farclip);
    (fog_start_frac * end, end)
}

/// The camera-in-WMO fog crossfade rate, `[0x8115b0] = 0.25`/s: 4 s in and 4 s out
/// (`0x6cefcb`–`0x6cf051`).
const WMO_FOG_RAMP_PER_SEC: f32 = 0.25;

/// The camera-in-WMO interior crossfade, the reference's `[0xce9bdc]`, its fog target staged at
/// `0x6cef43`–`0x6cef62`: in a WMO interior the scene fog, storm veil included, fades toward the
/// building's MFOG fog over 4 s, and the same `t` is the WMO skybox's slot alpha (`crate::skybox`
/// reads [`Self::t`]). The staged fog latches while the camera leaves, so the fade-out starts from
/// the room's fog. A fog-record switch inside a building snaps the staged target; the reference
/// re-arms a lerp there (`0x6cef92`) whose semantics are untraced.
#[derive(Resource, Default)]
pub struct WmoCrossfade {
    t: f32,
    staged: Option<crate::wmo_portal::WmoFogTarget>,
}

impl WmoCrossfade {
    /// The crossfade weight this frame, `[0, 1]`.
    pub fn t(&self) -> f32 {
        self.t
    }
    /// Advances the ramp by `dt` toward `target` and returns the committed `(color, start, end)`,
    /// staged as `end = min(end, farclip)` and `start = end × start_scalar` (`0x6cef56`).
    fn blend(
        &mut self,
        target: Option<crate::wmo_portal::WmoFogTarget>,
        scene_color: [f32; 3],
        scene_start: f32,
        scene_end: f32,
        farclip: f32,
        dt: f32,
    ) -> ([f32; 3], f32, f32) {
        if target.is_some() {
            self.staged = target;
        }
        let dir = if target.is_some() { 1.0 } else { -1.0 };
        self.t = (self.t + dir * WMO_FOG_RAMP_PER_SEC * dt).clamp(0.0, 1.0);
        let Some(s) = self.staged else {
            return (scene_color, scene_start, scene_end);
        };
        if self.t <= 0.0 {
            self.staged = None;
            return (scene_color, scene_start, scene_end);
        }
        let end = s.end.min(farclip);
        let start = end * s.start_scalar;
        let k = self.t;
        let mut color = scene_color;
        for (c, w) in color.iter_mut().zip(s.color) {
            *c += (w - *c) * k;
        }
        (
            color,
            scene_start + (start - scene_start) * k,
            scene_end + (end - scene_end) * k,
        )
    }
}

/// The time constant of [`ZoneFade`]'s ease, seconds: a jump between two zones is 95 % done after
/// three of them, about two seconds.
const ZONE_FADE_SECS: f32 = 0.7;
/// A sample point that moved further than this in one frame was teleported, yards. A taxi covers
/// about half a yard a frame, and 16 over a half-second hitch.
const ZONE_FADE_TELEPORT_YD: f32 = 60.0;

/// How far from the body an eye still orbits it, yards: the longest camera boom is 50. Past it the
/// view is elsewhere, on a cinematic's flight or a far-sight subject.
const ORBIT_REACH_YD: f32 = 60.0;

/// `$WOW_LIGHT_REFERENCE=1` restores the reference's light: sampled at the eye, with no ease.
fn reference_light() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("WOW_LIGHT_REFERENCE").is_ok_and(|v| v == "1"))
}

/// What the ease must not carry across: a change in any of these is a cut.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct ZoneCut {
    map: u32,
    submerged: benilla_formats::Submersion,
    ghost: bool,
}

/// The atmosphere on screen, easing toward the zone blend's.
///
/// Deviation: the reference commits its blend as sampled, because its spheres are applied nearest
/// last (`0x6d2d00`): where two full-strength spheres overlap, the one whose centre is nearer owns
/// the result, and the colours flip within a yard as the order changes.
#[derive(Default)]
pub(super) struct ZoneFade {
    shown: Option<(Atmosphere, [f32; 3], ZoneCut)>,
}

impl ZoneFade {
    /// The atmosphere to show this frame. `covered` is a loading screen, under which it cuts.
    fn step(
        &mut self,
        target: Atmosphere,
        pos: [f32; 3],
        cut: ZoneCut,
        covered: bool,
        dt: f32,
    ) -> Atmosphere {
        let next = match self.shown {
            Some((shown, from, was)) if !covered && was == cut && !teleported(from, pos) => {
                let eased = shown.lerp(&target, 1.0 - (-dt / ZONE_FADE_SECS).exp());
                // Landing on the target keeps `WowLighting` unchanged once the ease is over.
                if eased.looks_like(&target) {
                    target
                } else {
                    eased
                }
            }
            _ => target,
        };
        self.shown = Some((next, pos, cut));
        next
    }
}

/// Where the zone blend samples: the body while the eye orbits it, else the eye.
fn light_point(body: Option<Vec3>, eye: Option<Vec3>) -> Option<Vec3> {
    match (body, eye) {
        (Some(body), Some(eye)) if body.distance(eye) > ORBIT_REACH_YD => Some(eye),
        (body, eye) => body.or(eye),
    }
}

fn teleported(from: [f32; 3], to: [f32; 3]) -> bool {
    let d2: f32 = from.iter().zip(to).map(|(a, b)| (a - b).powi(2)).sum();
    d2 > ZONE_FADE_TELEPORT_YD * ZONE_FADE_TELEPORT_YD
}

/// Loads `Light.dbc` into the [`LightSampler`] and seeds [`WowLighting`] with spawn-zone noon for
/// frame 0; without client data it stays default.
pub(super) fn setup_lighting(
    mut commands: Commands,
    world_assets: Option<ResMut<WorldAssets>>,
    view: Res<crate::view::ViewDistance>,
    own_tables: Res<OwnLightTables>,
) {
    let Some(world_assets) = world_assets else {
        return;
    };
    let mut chain = world_assets.chain.lock_recover();
    // tortoise: a player's own tables beside the game's; a folder that does not read is named in
    // the log and leaves the game's alone.
    let own = own_tables.0.as_deref().and_then(|folder| {
        match LightCatalog::load_over(&mut chain, folder) {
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
    });
    let catalog = match LightCatalog::load(&mut chain) {
        Ok(cat) => Some(cat),
        Err(e) => {
            warn!("Light.dbc unavailable, using neutral daytime lighting: {e:#}");
            None
        }
    };
    // Noon (half-minute 1440), clear and dry, on the area-light blend, not the single-sphere
    // `pick_light` of `sample_noon`.
    let atmo = catalog
        .as_ref()
        .map(|c| {
            c.sample_blended(
                0,
                [SPAWN_XY.0, SPAWN_XY.1, 83.5],
                1440,
                false,
                benilla_formats::Submersion::Dry,
                false,
            )
        })
        .unwrap_or(Atmosphere::DEFAULT);
    if let Some(game) = catalog {
        commands.insert_resource(LightSampler { game, own });
    }
    info!(
        "Elwynn noon lighting from Light.dbc: sun diffuse {:?}, ambient {:?}",
        atmo.sun_diffuse, atmo.ambient
    );
    let (fog_start, fog_end) = scene_fog(atmo.fog_end, atmo.fog_start_frac, &view, None, false);
    commands.insert_resource(WowLighting {
        ambient: atmo.ambient,
        diffuse: atmo.sun_diffuse,
        spec: atmo.sun_color,
        sun_dir: daynight::sun_direction(720.0),
        celestial_dir: daynight::celestial_sun_direction(720.0),
        fog_color: atmo.fog_color,
        fog_start,
        fog_end,
        // The camera starts outdoors, so the interior fog equals the scene's.
        wmo_fog_color: atmo.fog_color,
        wmo_fog_start: fog_start,
        wmo_fog_end: fog_end,
        sky: atmo.sky,
        water_river: atmo.water_river,
        water_ocean: atmo.water_ocean,
        water_river_alpha: atmo.water_river_alpha,
        water_ocean_alpha: atmo.water_ocean_alpha,
        glow: quantize_glow(atmo.glow),
        sky_warp: daynight::sky_warp(720.0, atmo.highlight_sky),
        sun_disc_scale: daynight::sun_disc_scale(720.0),
        sun_flare_dn: daynight::sun_flare_dn(720.0),
        moon_dir_white: daynight::moon_direction(720.0),
        moon_disc_scale: daynight::moon_disc_scale(720.0),
        moon_flare_dn: daynight::moon_flare_dn(720.0),
        moon_dir_02: daynight::moon02_state(0.5).0, // day 0, noon
        moon02_disc_scale: daynight::moon02_state(0.5).1,
        star_alpha: daynight::star_alpha(720.0),
        sidn_night: daynight::sidn_night_fraction(720.0),
        celestial_tint: atmo.sun_color,
        cloud_density: atmo.cloud_density,
        cloud_colors: atmo.cloud_colors,
        storm_bcc: 0.0,
        cloud_glow_dir: daynight::celestial_sun_direction(720.0), // noon: the sun
        cloud_glow_track: daynight::cloud_glow_track(720.0),
    });
}

/// The reference's HSV value-only scale (`0x6d1620`: RGB to HSV `0x7bbc80`, V × f, HSV to RGB
/// `0x7bbd60`), used by the ocean depth ramp. With H and S fixed it scales every channel by `f`,
/// so it is exactly a plain multiply. Deviation: no 8-bit repack (`×255 + 512 >> 14`), because
/// this light lane is float end to end.
fn hsv_value_scale(c: [f32; 3], f: f32) -> [f32; 3] {
    [c[0] * f, c[1] * f, c[2] * f]
}

pub(super) fn update_time_lighting(
    world_time: Res<super::WorldTime>,
    sampler: Option<Res<LightSampler>>,
    debug: Res<DebugState>,
    cam: Query<&GlobalTransform, With<WorldCamera>>,
    current_map: Option<Res<CurrentMap>>,
    eye_liquid: crate::liquid::EyeLiquid,
    viewer: Res<crate::view::Viewer>,
    weather: Option<Res<crate::weather::WeatherState>>,
    (view, horizon, thunder): (
        Res<crate::view::ViewDistance>,
        Res<crate::far_view::Horizon>,
        Option<Res<crate::weather::Thunder>>,
    ),
    time: Res<Time>,
    wmo_fog: Res<crate::wmo_portal::CameraWmoFog>,
    mut wmo_ramp: ResMut<WmoCrossfade>,
    mut zone_fade: Local<ZoneFade>,
    mut clock: ResMut<GameClock>,
    mut lighting: ResMut<WowLighting>,
    // The last game minute `WOW_LIGHT_DUMP` printed and the last second `WOW_FOG_DUMP` did.
    mut last_dumps: Local<(Option<u32>, Option<u32>)>,
) {
    // `minute` drives the `Light.dbc` sample, the clock and the log; the fractional `minute_f`
    // drives the celestial positions and curves, which would otherwise step once per game minute.
    let (minute, minute_f, source) = if debug.lighting.follow_server_time {
        if world_time.live {
            (world_time.minute, world_time.minute_f, ClockSource::Server)
        } else {
            (
                world_time.minute,
                world_time.minute_f,
                ClockSource::Fallback,
            )
        }
    } else {
        let m = debug.lighting.manual_minute.min(1439);
        (m, m as f32, ClockSource::Manual)
    };
    // moon02's phase clock: the continuous day count, or under the manual scrub the day fraction.
    let day_f: f64 = match debug.lighting.follow_server_time {
        true => world_time.day,
        false => debug.lighting.manual_minute.min(1439) as f64 / 1440.0,
    };
    clock.minute = minute;
    clock.source = source;

    // Deviation: the area-light blend samples the player's body, because the camera's orbit would
    // otherwise recolour the world at a sphere's border with the player standing still. The
    // reference samples the eye (`0x6d2d00` reads `DNState+0x18`, stamped from the camera eye at
    // `0x482ea0`), which still stands in with no body, and in a view away from it
    // ([`light_point`]); the spawn point, until a camera exists.
    let body = viewer.at.filter(|_| !reference_light());
    let eye = cam.single().ok().map(GlobalTransform::translation);
    let wow_pos = light_point(body, eye).map_or([SPAWN_XY.0, SPAWN_XY.1, 83.5], bevy_to_wow);
    // The map must be the current continent: `Light.dbc` spheres are filtered by continent, and
    // the wrong map falls back to the other continent's global light.
    let map = current_map.as_ref().map_or(0, |m| m.0);
    // Submerged, the underwater `LightParams` (slot 1) replaces the atmosphere for every consumer;
    // the reference switches the active param and draws no overlay.
    let submerged = eye_liquid.submersion();
    // A ghost's atmosphere is `LightParams` slot 4, the death profile (`[0xce9bb0]`), at once.
    let ghost = viewer.ghost;
    // The storm blend: `bcc = min(1, density·4)` (`0x6d4500`) lerps the storm `LightParams` over
    // the clear one, every band at once; a zone without one falls back to its clear param.
    let storm = weather
        .as_ref()
        .map_or(0.0, |w| crate::weather::storm_blend(w.sky_density));
    let atmo = sampler
        .as_ref()
        .map(|s| {
            // Deviation (tortoise, the `lightTable` CVar): a player's own light tables stand in
            // the game's place while the setting asks for them, because the sky, the sunlight and
            // the mist's colours belong together and a player may bring a set of their own; off,
            // the reference's tables light the world.
            let cat = s.pick(view.light_table);
            let clear = cat.sample_blended(map, wow_pos, minute * 2, false, submerged, ghost);
            if storm > 0.0 {
                let stormy = cat.sample_blended(map, wow_pos, minute * 2, true, submerged, ghost);
                clear.lerp(&stormy, storm)
            } else {
                clear
            }
        })
        .unwrap_or(Atmosphere::DEFAULT);
    let atmo = if reference_light() {
        atmo
    } else {
        let cut = ZoneCut {
            map,
            submerged,
            ghost,
        };
        let dt = time.delta_secs();
        zone_fade.step(atmo, wow_pos, cut, viewer.world_covered, dt)
    };
    // tortoise: under the mist the evening's light comes from the sun one sees.
    let sun_dir = if view.mist > 0.0 {
        daynight::low_sun_direction(minute_f, view.mist)
    } else {
        daynight::sun_direction(minute_f)
    };
    let celestial_dir = daynight::celestial_sun_direction(minute_f);

    // Elwynn commits 125/500 clear and −139/278 at full storm (`0x6cee30`): the negative start is
    // the near veil, and the short storm end whites out the middle distance.
    // The underwater fog is the liquid's own, whatever stands on the horizon.
    let far = horizon.distance().filter(|_| !submerged.any());
    let (fog_start, fog_end) = scene_fog(atmo.fog_end, atmo.fog_start_frac, &view, far, ghost);
    // The interior crossfade is its own triple; the scene fog stays untouched. Submerged, the
    // underwater param owns the fog and the ramp is bypassed, as the reference snaps it for magma
    // and slime inside an MFOG interior (`0x6cef6f`); the reference's MFOG underwater block
    // (`+0x24`, flags 0x100/0x10) is not applied.
    let (wmo_fog_color, wmo_fog_start, wmo_fog_end) = if submerged.any() {
        (atmo.fog_color, fog_start, fog_end)
    } else {
        wmo_ramp.blend(
            wmo_fog.0,
            atmo.fog_color,
            fog_start,
            fog_end,
            view.farclip,
            time.delta_secs(),
        )
    };
    let moon02 = daynight::moon02_state(day_f);
    // The ocean depth ramp, ocean only: ambient (`DNState+0x178`) × `fac1` down to 0.5 (`0x6d28e0`)
    // and diffuse (`+0x174`) × `fac2` down to 0.75 (`0x6d28fe`) over the first 30 yd. The block's
    // fog-colour commit is dead, overwritten from the bands.
    let (fac1, fac2) = submerged
        .ocean_depth_factors(eye_liquid.eye_z())
        .unwrap_or((1.0, 1.0));
    let mut resolved = WowLighting {
        ambient: hsv_value_scale(atmo.ambient, fac1),
        diffuse: hsv_value_scale(atmo.sun_diffuse, fac2),
        spec: atmo.sun_color, // row 9, the specular colour
        sun_dir,
        celestial_dir,
        fog_color: atmo.fog_color,
        fog_start,
        fog_end,
        wmo_fog_color,
        wmo_fog_start,
        wmo_fog_end,
        sky: atmo.sky,
        // Area-blended like every band (`0x6d30e0` merges all 18 colour rows): a single-sphere pick
        // snaps the tint where a sphere's weight reaches zero.
        water_river: atmo.water_river,
        water_ocean: atmo.water_ocean,
        water_river_alpha: atmo.water_river_alpha,
        water_ocean_alpha: atmo.water_ocean_alpha,
        glow: quantize_glow(atmo.glow),
        sky_warp: daynight::sky_warp(minute_f, atmo.highlight_sky),
        sun_disc_scale: daynight::sun_disc_scale(minute_f),
        sun_flare_dn: daynight::sun_flare_dn(minute_f),
        moon_dir_white: daynight::moon_direction(minute_f),
        moon_disc_scale: daynight::moon_disc_scale(minute_f),
        moon_flare_dn: daynight::moon_flare_dn(minute_f),
        moon_dir_02: moon02.0,
        moon02_disc_scale: moon02.1,
        star_alpha: daynight::star_alpha(minute_f),
        sidn_night: daynight::sidn_night_fraction(minute_f),
        celestial_tint: atmo.sun_color,
        cloud_density: atmo.cloud_density,
        cloud_colors: atmo.cloud_colors,
        // The one `bcc` that also weighted the storm blend above (`0x6d4500`).
        storm_bcc: storm,
        // The sun by day, the white moon by night (`0x6cfb00`).
        cloud_glow_dir: if daynight::cloud_glow_is_sun(minute_f) {
            celestial_dir
        } else {
            daynight::moon_direction(minute_f)
        },
        cloud_glow_track: daynight::cloud_glow_track(minute_f),
    };
    // tortoise: a strike of lightning lights the frame; without the `thunder` CVar there is none.
    if let Some(flash) = thunder.as_ref().map(|t| t.flash).filter(|f| *f > 0.0) {
        crate::weather::lit(&mut resolved, flash);
    }
    // tortoise: with Lamp Light on the night's own light comes down, so that the lamps carry the
    // picture (`$WOW_LAMP_NIGHT=<0..1>`, the share taken off at deep night and full Lamp Light; 0
    // keeps the night as it is).
    // Deviation (tortoise, a darker night under Lamp Light): 1.12.1 lights the night by its
    // ambient and moon colours alone and has no lamps that light the ground, because with lamps
    // lighting the ground at the reference's night brightness they hardly show.
    if view.lamp_light > 0.0 {
        static DIM: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
        let dim = *DIM.get_or_init(|| {
            std::env::var("WOW_LAMP_NIGHT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(LAMP_NIGHT_DIM)
        });
        let keep = lamp_night_keep(view.lamp_light, celestial_dir.y, dim);
        resolved.ambient = hsv_value_scale(resolved.ambient, keep);
        resolved.diffuse = hsv_value_scale(resolved.diffuse, keep);
    }
    // Assigned only on a change: the deref marks the resource changed, and readers gate on that.
    if *lighting != resolved {
        *lighting = resolved;
    }
    // `WOW_FOG_DUMP=1` prints the committed scene and interior fog and the ramp `t` once a second;
    // `=frame` prints every frame, which a target flipping frame to frame needs.
    static FOG_DUMP: std::sync::OnceLock<Option<std::ffi::OsString>> = std::sync::OnceLock::new();
    if let Some(mode) = FOG_DUMP.get_or_init(|| std::env::var_os("WOW_FOG_DUMP")) {
        let sec = (mode.as_os_str() != "frame").then(|| time.elapsed_secs() as u32);
        if sec.is_none() || last_dumps.1 != sec {
            last_dumps.1 = sec;
            let b = |c: [f32; 3]| c.map(|v| (v * 255.0).round() as i32);
            eprintln!(
                "[fog] t {:.2} target {:?} scene {:?} {:.0}/{:.0} interior {:?} {:.0}/{:.0}",
                wmo_ramp.t,
                wmo_fog.0,
                b(resolved.fog_color),
                resolved.fog_start,
                resolved.fog_end,
                b(resolved.wmo_fog_color),
                resolved.wmo_fog_start,
                resolved.wmo_fog_end,
            );
        }
    }
    // `WOW_LIGHT_DUMP=1` prints the resolved light once per game minute, led by the map and
    // position it sampled, which `benilla-extract lightblend <map> <x> <y> <z> <minute>` replays
    // offline; `=frame` prints every frame, for anything positional.
    static LIGHT_DUMP: std::sync::OnceLock<Option<std::ffi::OsString>> = std::sync::OnceLock::new();
    if let Some(mode) = LIGHT_DUMP.get_or_init(|| std::env::var_os("WOW_LIGHT_DUMP")) {
        let key = (mode.as_os_str() != "frame").then_some(minute);
        if key.is_some() && last_dumps.0 == key {
            return;
        }
        last_dumps.0 = key;
        let b = |c: [f32; 3]| [c[0] * 255.0, c[1] * 255.0, c[2] * 255.0].map(|v| v.round() as i32);
        eprintln!(
            // The tail prints the ocean ramp's factors and the eye depth they came from.
            "[light] map {map} at ({:.1}, {:.1}, {:.1}) minute {minute} ({source:?}) ambient {:?} diffuse {:?} spec {:?} sun_dir {:.3} fog {:?} start/end {:.0}/{:.0} submersion {submerged:?} eye_z {:.1} ocean_fac {:.4}/{:.4}",
            wow_pos[0],
            wow_pos[1],
            wow_pos[2],
            b(resolved.ambient),
            b(resolved.diffuse),
            b(resolved.spec),
            resolved.sun_dir,
            b(resolved.fog_color),
            resolved.fog_start,
            resolved.fog_end,
            eye_liquid.eye_z(),
            fac1,
            fac2,
        );
    }
}

/// The clear colour is the row-7 fog colour, so a fully fogged texel at the far plane meets the
/// void behind it without a seam.
pub(super) fn apply_sky_backdrop(
    lighting: Option<Res<WowLighting>>,
    mut clear: ResMut<ClearColor>,
    mut last: Local<Option<[f32; 3]>>,
) {
    let Some(l) = lighting else {
        return;
    };
    if *last == Some(l.fog_color) {
        return;
    }
    *last = Some(l.fog_color);
    // The buffer holds gamma bytes, so the clear writes the DBC value raw (`linear_rgb` converts
    // nothing); the frame's one decode is the FFXGlow combine.
    clear.0 = Color::linear_rgb(l.fog_color[0], l.fog_color[1], l.fog_color[2]);
}

#[cfg(test)]
mod zone_fade_tests {
    use super::{light_point, ZoneCut, ZoneFade};
    use benilla_formats::{Atmosphere, Submersion};
    use bevy::math::Vec3;

    const DRY: ZoneCut = ZoneCut {
        map: 0,
        submerged: Submersion::Dry,
        ghost: false,
    };
    const HERE: [f32; 3] = [-5341.0, -406.0, 483.0];
    const DT: f32 = 1.0 / 60.0;

    fn fog(r: f32) -> Atmosphere {
        Atmosphere {
            fog_color: [r; 3],
            ..Atmosphere::DEFAULT
        }
    }

    /// A fade already showing fog 0.0 at [`HERE`].
    fn at_zero() -> ZoneFade {
        let mut fade = ZoneFade::default();
        assert_eq!(fade.step(fog(0.0), HERE, DRY, false, DT).fog_color[0], 0.0);
        fade
    }

    /// A Tauren intro opens 1741 yd from the body, and Mind Vision looks out of another unit: the
    /// light is that place's, not the body's.
    #[test]
    fn a_view_away_from_the_body_is_lit_where_it_is() {
        let body = Vec3::new(10.0, 20.0, 30.0);
        let orbit = body + Vec3::new(0.0, 30.0, 40.0);
        let away = body + Vec3::new(0.0, 0.0, 1741.0);
        assert_eq!(light_point(Some(body), Some(orbit)), Some(body));
        assert_eq!(light_point(Some(body), Some(away)), Some(away));
        assert_eq!(light_point(None, Some(away)), Some(away));
        assert_eq!(light_point(Some(body), None), Some(body));
        assert_eq!(light_point(None, None), None);
    }

    #[test]
    fn a_zone_flip_eases_and_lands_exactly() {
        let mut fade = at_zero();
        let mut last = 0.0;
        for frame in 0..60 * 20 {
            let r = fade.step(fog(1.0), HERE, DRY, false, DT).fog_color[0];
            assert!(r >= last && r - last < 0.03, "frame {frame}: {last} -> {r}");
            last = r;
        }
        assert_eq!(
            last, 1.0,
            "the ease lands on the target, so the light rests"
        );
    }

    #[test]
    fn a_cut_shows_the_target_at_once() {
        let there = [HERE[0] + 500.0, HERE[1], HERE[2]];
        let ghost = ZoneCut { ghost: true, ..DRY };
        let map = ZoneCut { map: 1, ..DRY };
        for (pos, cut, covered) in [
            (there, DRY, false),
            (HERE, ghost, false),
            (HERE, map, false),
            (HERE, DRY, true),
        ] {
            let r = at_zero().step(fog(1.0), pos, cut, covered, DT).fog_color[0];
            assert_eq!(r, 1.0);
        }
    }
}

#[cfg(test)]
mod ocean_ramp_tests {
    use super::hsv_value_scale;

    /// A textbook `RGB → HSV → RGB` round trip, the reference's detour written out.
    fn round_trip_v_scale(c: [f32; 3], f: f32) -> [f32; 3] {
        let (r, g, b) = (c[0], c[1], c[2]);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let v = max;
        let sat = if max == 0.0 { 0.0 } else { (max - min) / max };
        let hue = if max == min {
            0.0
        } else if max == r {
            60.0 * (((g - b) / (max - min)) % 6.0)
        } else if max == g {
            60.0 * ((b - r) / (max - min) + 2.0)
        } else {
            60.0 * ((r - g) / (max - min) + 4.0)
        };
        // V *= f, H and S untouched, as `0x6d1620` does.
        let v = v * f;
        // HSV -> RGB
        let cc = v * sat;
        let x = cc * (1.0 - (((hue / 60.0) % 2.0) - 1.0).abs());
        let m = v - cc;
        let (r1, g1, b1) = match (hue / 60.0).floor() as i32 {
            0 => (cc, x, 0.0),
            1 => (x, cc, 0.0),
            2 => (0.0, cc, x),
            3 => (0.0, x, cc),
            4 => (x, 0.0, cc),
            _ => (cc, 0.0, x),
        };
        [r1 + m, g1 + m, b1 + m]
    }

    /// The value-only scale equals a plain multiply, greys and black (hue undefined) included.
    #[test]
    fn the_hsv_detour_is_a_plain_multiply() {
        let colours = [
            [0.8, 0.4, 0.1],
            [0.1, 0.1, 0.1],
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0],
            [0.2, 0.9, 0.55],
            [0.0, 0.3, 0.7],
        ];
        for c in colours {
            for f in [1.0f32, 0.875, 0.75, 0.5] {
                let want = round_trip_v_scale(c, f);
                let got = hsv_value_scale(c, f);
                for i in 0..3 {
                    assert!(
                        (want[i] - got[i]).abs() < 1e-6,
                        "{c:?} × {f}: HSV round trip {want:?} vs multiply {got:?}"
                    );
                }
            }
        }
    }
}

/// The share of the night's own light that Lamp Light takes off at deep night, at a setting of 1
/// or more.
pub const LAMP_NIGHT_DIM: f32 = 0.35;

/// What is left of the night's ambient and moon light under Lamp Light: all of it by day, and
/// `1 - dim` at deep night with the setting at 1 or more; a lower setting takes less.
pub fn lamp_night_keep(lamp_light: f32, sun_height: f32, dim: f32) -> f32 {
    let t = ((0.05 - sun_height) / 0.17).clamp(0.0, 1.0);
    let night = t * t * (3.0 - 2.0 * t);
    1.0 - dim.clamp(0.0, 1.0) * lamp_light.clamp(0.0, 1.0) * night
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wmo_portal::WmoFogTarget;

    /// The 4 s crossfade (`[0x8115b0]` = 0.25/s): the staged fog latches on exit and releases at 0.
    #[test]
    fn wmo_fog_ramp_fades_in_and_out_over_four_seconds() {
        let mut ramp = WmoCrossfade::default();
        let target = WmoFogTarget {
            color: [1.0, 0.5, 0.0],
            end: 194.4,
            start_scalar: 0.25,
        };
        let scene = ([0.2, 0.2, 0.2], -139.0, 278.0);
        // 2 s in: the end is midway between the storm's 278 and the room's 194.4.
        let (_, _, end) = ramp.blend(Some(target), scene.0, scene.1, scene.2, 1100.0, 2.0);
        assert!((ramp.t - 0.5).abs() < 1e-6);
        assert!((end - (278.0 + (194.4 - 278.0) * 0.5)).abs() < 1e-3);
        // 4 s in: the room's fog alone, start = end × scalar.
        let (color, start, end) = ramp.blend(Some(target), scene.0, scene.1, scene.2, 1100.0, 2.0);
        assert!((end - 194.4).abs() < 1e-3);
        assert!((start - 194.4 * 0.25).abs() < 1e-3);
        assert!((color[0] - 1.0).abs() < 1e-6);
        // 2 s out with no target: the latched room fog still blends at half weight.
        let (_, _, end) = ramp.blend(None, scene.0, scene.1, scene.2, 1100.0, 2.0);
        assert!((ramp.t - 0.5).abs() < 1e-6);
        assert!((end - (278.0 + (194.4 - 278.0) * 0.5)).abs() < 1e-3);
        // 4 s out: the scene fog verbatim.
        let (color, start, end) = ramp.blend(None, scene.0, scene.1, scene.2, 1100.0, 2.0);
        assert_eq!((color, start, end), scene);
        let (c2, s2, e2) = ramp.blend(None, scene.0, scene.1, scene.2, 1100.0, 2.0);
        assert_eq!((c2, s2, e2), scene);
        assert!(ramp.staged.is_none(), "latch releases at t = 0");
    }

    fn view(farclip: f32, fog: f32) -> crate::view::ViewDistance {
        crate::view::ViewDistance {
            farclip,
            nearclip: 0.1,
            environment: 1.0,
            fog,
            cliff_detail: false,
            light_table: false,
            thunder: false,
            cloud_banks: false,
            horizon: 0.0,
            mist: 0.0,
            drift: 1.0,
            drift_speed: 1.0,
            patches: 1.0,
            lamp_light: 0.0,
            grass_wind: 0.0,
            sun_shafts: 0.0,
            water_detail: 0.0,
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

    /// A record end past the farclip commits the farclip (`0x6cef43` against `[0xce9b94]`), and
    /// the start scales off the clamped end.
    #[test]
    fn wmo_fog_staging_clamps_end_to_farclip() {
        let mut ramp = WmoCrossfade::default();
        let target = WmoFogTarget {
            color: [1.0; 3],
            end: 444.4,
            start_scalar: 0.25,
        };
        let (_, start, end) = ramp.blend(Some(target), [0.0; 3], 0.0, 200.0, 300.0, 4.0);
        assert!((end - 300.0).abs() < 1e-4);
        assert!((start - 75.0).abs() < 1e-4);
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
