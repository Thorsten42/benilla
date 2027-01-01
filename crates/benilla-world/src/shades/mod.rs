//! tortoise: drawn shadows, the setting `shadows` ([`crate::view::ViewDistance::shadows`]).
//!
//! One picture of depths along the light's own direction, looked down from the sun, in two layers:
//! trees and buildings in the first, which is drawn anew only when the frame it covers moves, and
//! bodies in the second, every frame. Both are drawn from what already lies on the graphics chip
//! ([`crate::static_gx`]'s retained buffers, the bodies' own meshes posed by
//! [`crate::rig_palette`]'s rows), so a frame costs the processor a list and a few draws.
//!
//! The ground, the ground cover, walls and standing models read it (`shade.wesl`) by the law the
//! reference has for a map's baked shadow: a flat three tenths darker, no sheen. The ground's baked
//! shadows hold for a sun of [`BAKED`] degrees; by day in fair weather they step aside for the drawn
//! ones, which let the sun through where the crowns do, and the sunlight on what is lit is warm and
//! strong and the shade deep and cool ([`sun`], `shade.wesl`'s `sunlight`). In rain at noon and at
//! midnight, when the light is highest, the baked ones stand, and step aside as it sinks. A
//! body casts and does not receive: its light already follows the ground's baked shadow
//! ([`crate::entity_shade`]).
//!
//! The highest step asks the trees and buildings themselves, with rays ([`rays`]), where the
//! graphics chip can.
//!
//! Deviation (tortoise, the `shadows` CVar): the reference has a map's baked shadows and the oval
//! under a body alone, because its renderer has no depth picture to ask. 0, the default, is that.

use bevy::math::DVec3;
use bevy::prelude::*;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};

mod ray_scene;
mod rays;
mod render;
pub(crate) use render::ShadesPicture;

/// The light buffer's rows of it, behind the wind's; `shade.wesl`'s `Shade`.
pub(crate) const ROWS: usize = 5;

/// The light never comes in flatter than this, degrees, or a tree's shadow would lie over a field.
const LOWEST: f32 = 17.0;
/// The height of the sun the maps' shadows are baked in, degrees: the trees' crowns of two Elwynn
/// tiles thrown onto the baked shadows agree with them best between 45 and 50.
const BAKED: f32 = 48.0;
/// The light's height moves in steps of this, degrees: the first layer is drawn anew at each.
const TURN: f32 = 0.1;
/// The frame moves in steps of this share of its reach.
const STRIDE: f64 = 0.125;
/// How far beyond the reach something may stand toward the light and still throw a shadow into it,
/// yards.
const TOWARD: f32 = 160.0;
/// Bodies cast within this, yards, however far the rest reaches.
const BODIES: f32 = 60.0;

/// Half the side of the second, finer picture of what stands round the eye, yards, at the steps
/// whose own reaches far enough to be coarse: single leaves and twigs show in it. The frame moves
/// in steps of an eighth of its reach, so at the farthest one the eye has 37 yards of it left.
const NEAR: f32 = 50.0;

/// How open the trees' crowns are to the sun, 0 closed to 1: at a noise above the rest of it, so
/// this lets the sun through about a quarter of a crown.
const GAPS: f32 = 0.42;

/// How high the shadows' light stands, degrees, for a world light `high` degrees up. That goes from
/// 20 (06:00, 18:00) to 37 (noon, midnight), lower in the evening under the Fog; the shadows go as
/// high as the baked ones.
fn height(high: f32) -> f32 {
    let t = ((high - 20.0) / 17.0).clamp(0.0, 1.0);
    (high + (BAKED - 37.0) * t).max(LOWEST)
}

/// How far the baked shadows step aside with the shadows' light at `height` degrees.
fn aside(height: f32) -> f32 {
    let t = ((BAKED - 3.0 - height) / 7.0).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How strongly the sun shines, 0 to 1, for the visible one at `height` (the sine of it) and a storm
/// of `storm`: `shade.wesl`'s `sunlight` law and the ground's drawn shadows at every hour of the
/// day go by it. In steps, as the first layer is drawn anew when the frame changes.
///
/// `$WOW_SHADE_SUN` (0 to 2) scales it for a session; at 0 the baked shadows and their flat law
/// stay the ground's at noon.
pub(crate) fn sun(height: f32, storm: f32) -> f32 {
    static DIAL: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    let dial = *DIAL.get_or_init(|| {
        std::env::var("WOW_SHADE_SUN")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .map_or(1.0, |v| v.clamp(0.0, 2.0))
    });
    let up = (height / 0.25).clamp(0.0, 1.0);
    let sun = dial * up * up * (3.0 - 2.0 * up) * (1.0 - storm.clamp(0.0, 1.0));
    (sun * 32.0).round() / 32.0
}

impl Step {
    /// How many times finer the picture round the eye is ([`NEAR`]); `None` where there is none.
    pub(crate) fn near(&self) -> Option<f32> {
        (self.still && self.reach > 2.0 * NEAR).then_some(self.reach / NEAR)
    }
}

/// What one step of the slider means.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Step {
    /// Half the side of the square round the eye that has drawn shadows, yards.
    pub(crate) reach: f32,
    /// The picture's side, texels.
    pub(crate) size: u32,
    /// Trees and buildings cast too, and the map's baked shadows step aside for them.
    pub(crate) still: bool,
    /// Softer edges: nine readings instead of four.
    pub(crate) soft: bool,
    /// What stands is asked of it with rays ([`rays`]), where the chip can; the pictures stay for
    /// what the rays do not see.
    pub(crate) rays: bool,
}

/// The slider's steps: 0 has none.
pub(crate) fn step(shadows: f32) -> Option<Step> {
    let at = shadows.round() as i32;
    let (reach, size, still, soft) = match at {
        ..=0 => return None,
        1 => (45.0, 1024, false, false),
        2 => (60.0, 2048, true, false),
        3 => (120.0, 2048, true, false),
        _ => (200.0, 4096, true, true),
    };
    Some(Step {
        reach,
        size,
        still,
        soft,
        rays: at >= 5,
    })
}

/// The picture's frame: where it lies and which way it looks. Compared to tell whether the first
/// layer still stands.
#[derive(Resource, Clone, Copy, PartialEq, Debug, Default, ExtractResource)]
#[extract_app(bevy::render::RenderApp)]
pub struct ShadesFrame {
    pub(crate) step: Option<Step>,
    pub(crate) centre: Vec3,
    /// The picture's right and up, and the way to the light.
    pub(crate) axes: [Vec3; 3],
    /// How strongly the sun shines ([`sun`]); 0 where only bodies cast.
    sun: f32,
}

impl ShadesFrame {
    /// The frame for the setting's `shadows`, round the `eye`, in light that travels `travel` and
    /// a sun as strong as `sun`.
    pub(crate) fn of(shadows: f32, eye: Vec3, travel: Vec3, sun: f32) -> Self {
        let Some(step) = step(shadows) else {
            return Self::default();
        };
        let to = -travel.normalize_or(Vec3::NEG_Y);
        let level = Vec3::new(to.x, 0.0, to.z).normalize_or(Vec3::X);
        let high = height(to.y.asin().to_degrees());
        let high = ((high / TURN).round() * TURN).to_radians();
        let to = level * high.cos() + Vec3::Y * high.sin();
        let right = Vec3::Y.cross(to).normalize();
        let up = to.cross(right);
        // The centre goes in whole texels, so what stands still is drawn the same after a step.
        let texel = 2.0 * f64::from(step.reach) / f64::from(step.size);
        let stride = (f64::from(step.reach) * STRIDE / texel).round() * texel;
        let mut centre = DVec3::ZERO;
        for axis in [right, up, to] {
            let axis = axis.as_dvec3();
            centre += axis * ((eye.as_dvec3().dot(axis) / stride).round() * stride);
        }
        Self {
            step: Some(step),
            centre: centre.as_vec3(),
            axes: [right, up, to],
            sun: if step.still { sun } else { 0.0 },
        }
    }

    /// Half the depth the picture holds, yards.
    fn half_depth(step: Step) -> f32 {
        step.reach * 1.5 + TOWARD
    }

    /// `shade.wesl`'s `Shade`: a place less the centre against each of the first three rows gives
    /// the picture's two sides and its depth, 1 nearest the light.
    pub(crate) fn rows(&self) -> [[f32; 4]; ROWS] {
        let Some(step) = self.step else {
            return [[0.0; 4]; ROWS];
        };
        let half = Self::half_depth(step);
        let texel = 2.0 * step.reach / step.size as f32;
        let row = |v: Vec3, w: f32| [v.x, v.y, v.z, w];
        [
            row(self.axes[0] / step.reach, texel),
            row(self.axes[1] / step.reach, 1.0 / step.size as f32),
            // The bias: a hand's breadth and what a slope climbs across a texel.
            row(
                self.axes[2] / (2.0 * half),
                (0.05 + 1.2 * texel) / (2.0 * half),
            ),
            row(self.centre, 1.0 + self.sun),
            [
                step.near().unwrap_or(f32::from(u8::from(step.still))),
                if step.rays {
                    2.0
                } else {
                    f32::from(u8::from(step.soft))
                },
                BODIES.min(step.reach) / step.reach,
                aside(self.axes[2].y.asin().to_degrees()).max(self.sun.min(1.0)),
            ],
        ]
    }

    /// `shades_cast.wesl`'s `gaps`: how far a ray of light moves in x and z over a yard of height, and
    /// how open the crowns are to the sun ([`GAPS`]; `$WOW_SHADE_GAPS` for a session).
    pub(crate) fn gaps(&self) -> [f32; 4] {
        static DIAL: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
        let open = *DIAL.get_or_init(|| {
            std::env::var("WOW_SHADE_GAPS")
                .ok()
                .and_then(|v| v.parse::<f32>().ok())
                .map_or(GAPS, |v| v.clamp(0.0, 1.0))
        });
        let to = self.axes[2];
        if self.step.is_none() || self.sun <= 0.0 {
            return [0.0; 4];
        }
        [to.x / to.y, to.z / to.y, open, 0.0]
    }

    /// Whether a body standing at `feet` has a drawn shadow in place of its oval.
    pub fn covers(&self, feet: Vec3) -> bool {
        self.step.is_some_and(|step| {
            let q = feet - self.centre;
            let reach = 0.8 * step.reach.min(BODIES);
            q.dot(self.axes[0]).abs().max(q.dot(self.axes[1]).abs()) < reach
        })
    }
}

/// The frame's resource, its extract and the pass.
pub(crate) struct ShadesPlugin;

impl Plugin for ShadesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ShadesFrame>()
            .add_plugins(ExtractResourcePlugin::<ShadesFrame>::default());
        render::build(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIGHT: Vec3 = Vec3::new(0.6, -0.5, 0.6);

    fn seen(frame: &ShadesFrame, at: Vec3) -> Vec3 {
        let rows = frame.rows();
        let q = at - Vec3::from_slice(&rows[3][..3]);
        Vec3::from_array([0, 1, 2].map(|i| Vec3::from_slice(&rows[i][..3]).dot(q)))
    }

    #[test]
    fn off_there_is_no_frame_and_no_row() {
        let off = ShadesFrame::of(0.0, Vec3::splat(9000.0), LIGHT, 0.0);
        assert_eq!(off, ShadesFrame::default());
        assert_eq!(off.rows(), [[0.0; 4]; ROWS]);
        assert!(!off.covers(Vec3::ZERO));
    }

    /// The eye stands well inside the picture, what stands toward the light is nearer to it, and
    /// everything along one ray of light falls on one texel: that is a shadow.
    #[test]
    fn a_ray_of_light_falls_on_one_texel() {
        let eye = Vec3::new(-9407.0, 60.0, 92.0);
        for shadows in [1.0, 2.0, 3.0, 4.0, 5.0] {
            let frame = ShadesFrame::of(shadows, eye, LIGHT, 0.0);
            let step = frame.step.unwrap();
            let at = seen(&frame, eye);
            assert!(
                at.x.abs() < 0.2 && at.y.abs() < 0.2 && at.z.abs() < 0.2,
                "{at}"
            );
            let nearer = seen(&frame, eye + frame.axes[2] * 20.0);
            assert!(nearer.z > at.z + 1e-3);
            let texel = 2.0 / step.size as f32;
            assert!((nearer.x - at.x).abs() < texel && (nearer.y - at.y).abs() < texel);
        }
    }

    /// The rays' step has the pictures of the one below it, for what the rays do not see and for a
    /// chip without them, and says so in the row the shader goes by.
    #[test]
    fn the_rays_stand_on_the_highest_pictures() {
        let (below, rays) = (step(4.0).unwrap(), step(5.0).unwrap());
        assert!(rays.rays && !below.rays);
        assert_eq!(
            Step {
                rays: false,
                ..rays
            },
            below
        );
        let kind = |shadows| ShadesFrame::of(shadows, Vec3::ZERO, LIGHT, 1.0).rows()[4][1];
        assert_eq!([2.0, 3.0, 4.0, 5.0].map(kind), [0.0, 0.0, 1.0, 2.0]);
    }

    /// A step of the eye moves the frame by whole texels or not at all, so nothing that stands
    /// still shimmers.
    #[test]
    fn the_frame_moves_by_whole_texels() {
        let eye = Vec3::new(-9407.0, 60.0, 92.0);
        let first = ShadesFrame::of(3.0, eye, LIGHT, 0.0);
        let texel = 2.0 / first.step.unwrap().size as f32;
        let mut moved = 0;
        for i in 1..60 {
            let eye = eye + Vec3::new(i as f32, 0.3 * i as f32, -0.7 * i as f32);
            let then = ShadesFrame::of(3.0, eye, LIGHT, 0.0);
            if then == first {
                continue;
            }
            moved += 1;
            let tree = eye + Vec3::new(3.3, 1.7, -8.1);
            let off = (seen(&then, tree) - seen(&first, tree)) / texel;
            for v in [off.x, off.y] {
                assert!((v - v.round()).abs() < 0.03, "{v}");
            }
        }
        assert!(moved > 20 && moved < 59, "{moved}");
    }

    /// At noon the drawn shadows fall as the baked ones and those stand; at 18:00 they have gone.
    #[test]
    fn the_baked_shadows_stand_while_the_sun_is_as_high_as_theirs() {
        let at = |high: f32, sun: f32| {
            let (y, x) = high.to_radians().sin_cos();
            ShadesFrame::of(3.0, Vec3::ZERO, Vec3::new(x, -y, 0.0), sun).rows()
        };
        let noon = at(37.0, 0.0);
        assert!((noon[2][1].atan2(noon[2][0].abs()).to_degrees() - BAKED).abs() < 0.2);
        assert_eq!(noon[4][3], 0.0);
        assert_eq!(at(20.0, 0.0)[4][3], 1.0);
        assert_eq!(at(4.0, 0.0)[4][3], 1.0);
        // With a sun the drawn ones have the ground at noon too, and it has its own law.
        assert_eq!(at(37.0, 1.0)[4][3], 1.0);
        assert_eq!(at(37.0, 1.0)[3][3], 2.0);
        assert_eq!(at(37.0, 0.0)[3][3], 1.0);
    }

    /// The sun is up by day and gone at night and in a storm, and bodies alone bring none.
    #[test]
    fn the_sun_shines_by_day_in_fair_weather() {
        assert_eq!(sun(0.9, 0.0), 1.0);
        assert_eq!(sun(-0.1, 0.0), 0.0);
        assert_eq!(sun(0.9, 1.0), 0.0);
        let low = sun(0.12, 0.0);
        assert!(
            low > 0.0 && low < 1.0 && (low * 32.0).fract() == 0.0,
            "{low}"
        );
        assert_eq!(
            ShadesFrame::of(1.0, Vec3::ZERO, LIGHT, 1.0).rows()[3][3],
            1.0
        );
    }

    /// The low sun of the evening throws no shadow longer than a light at [`LOWEST`] does.
    #[test]
    fn the_light_is_never_flatter_than_the_lowest() {
        let flat = ShadesFrame::of(2.0, Vec3::ZERO, Vec3::new(1.0, -0.02, 1.0), 0.0);
        let high = flat.axes[2].y.asin().to_degrees();
        assert!((high - LOWEST).abs() < 0.2, "{high}");
    }
}
