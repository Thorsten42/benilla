//! tortoise: a strike's channel in the sky (the `thunder` CVar, [`crate::weather::Thunder`]): a
//! jagged line with a few branches from the cloud base to the ground, drawn as a glare (added
//! light at the sky's far depth, so the land before it hides its foot) on a quad that stands at
//! the strike's bearing. Four shapes, drawn once at the start into one texture. Without a strike
//! the quads are hidden, so the reference's frame is the reference's.

use bevy::asset::RenderAssetUsages;
use bevy::image::Image;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

/// The channels' shapes, [`crate::weather::BOLT_SHAPES`] of them side by side in the texture.
pub(super) const SHAPES: u8 = crate::weather::BOLT_SHAPES;
/// One shape's cell in the texture, pixels: half as wide as tall, like its quad.
const CELL: (u32, u32) = (128, 256);
/// The cloud base a channel comes out of, yards over the eye.
const CLOUDS: f32 = 380.0;
/// The highest a channel's top stands in the view (a strike next to the eye), and how far its
/// foot reaches under the horizon, radians of elevation.
const TOP: f32 = 0.96;
const FOOT: f32 = -0.05;
/// The quad's distance from the eye, the glares' (`follow::GLARE_DIST`): its depth is the sky's.
const DIST: f32 = 12.0;

/// A stable `[0, 1)` from an index.
fn hash01(n: u32) -> f32 {
    let mut x = n.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    x = (x ^ (x >> 16)).wrapping_mul(2_246_822_519);
    x ^= x >> 13;
    (x & 0x00ff_ffff) as f32 / 0x0100_0000 as f32
}

/// One stretch of a channel in its cell's pixels, with its share of the main channel's light.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stretch {
    from: Vec2,
    to: Vec2,
    share: f32,
}

/// The channel of the shape `shape`: the main one from the cell's top to its bottom in 24
/// stretches that wander sideways and are drawn back to the middle, and three branches that
/// leave it in its upper two thirds and run out downwards and to one side.
fn channel(shape: u32) -> Vec<Stretch> {
    const STEPS: u32 = 24;
    let (w, h) = (CELL.0 as f32, CELL.1 as f32);
    let roll = |i: u32| hash01(shape * 7919 + i);
    let mut points = Vec::with_capacity(STEPS as usize + 1);
    let mut x = 0.5 + 0.2 * (roll(0) - 0.5);
    for i in 0..=STEPS {
        points.push(Vec2::new(x * w, i as f32 / STEPS as f32 * h));
        x = (0.5 + (x - 0.5) * 0.9 + 0.13 * (roll(1 + i) - 0.5)).clamp(0.2, 0.8);
    }
    let mut out: Vec<Stretch> = points
        .windows(2)
        .map(|p| Stretch {
            from: p[0],
            to: p[1],
            share: 1.0,
        })
        .collect();
    for branch in 0..3u32 {
        let seed = 100 + branch * 40;
        let start = 3 + (roll(seed) * 13.0) as usize;
        let side = if roll(seed + 1) < 0.5 { -1.0 } else { 1.0 };
        let steps = 5 + (roll(seed + 2) * 5.0) as u32;
        let mut at = points[start];
        for i in 0..steps {
            let step = Vec2::new(
                side * (0.02 + 0.05 * roll(seed + 3 + i)) * w,
                (0.015 + 0.025 * roll(seed + 20 + i)) * h,
            );
            out.push(Stretch {
                from: at,
                to: at + step,
                // A branch is fainter than the channel and dies away.
                share: 0.5 * (1.0 - i as f32 / steps as f32).max(0.25),
            });
            at += step;
        }
    }
    out
}

/// How far `p` lies from the stretch `s`, pixels.
fn off(p: Vec2, s: &Stretch) -> f32 {
    let along = s.to - s.from;
    let t = ((p - s.from).dot(along) / along.length_squared().max(1e-6)).clamp(0.0, 1.0);
    p.distance(s.from + along * t)
}

/// A channel's light at `p` of its cell, 0 to 1: a core a pixel wide in a glow of a few, the
/// strongest stretch's; nothing at the cell's sides, and it comes out of the cloud at the top.
fn glow(stretches: &[Stretch], p: Vec2) -> f32 {
    let (w, h) = (CELL.0 as f32, CELL.1 as f32);
    let light = stretches
        .iter()
        .map(|s| {
            let d = off(p, s);
            s.share * ((-(d / 1.1) * (d / 1.1)).exp() + 0.3 * (-d / 5.0).exp())
        })
        .fold(0.0, f32::max);
    let smooth = |t: f32| {
        let t = t.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let side = smooth(p.x.min(w - p.x) / 8.0);
    light.min(1.0) * side * smooth(p.y / (0.08 * h))
}

/// The texture of all shapes side by side: a pale blue-white whose alpha is the channel's light.
pub(super) fn channels() -> Image {
    let (w, h) = CELL;
    let width = w * u32::from(SHAPES);
    let mut data = vec![0u8; (width * h * 4) as usize];
    for shape in 0..u32::from(SHAPES) {
        let stretches = channel(shape);
        for y in 0..h {
            for x in 0..w {
                let a = glow(&stretches, Vec2::new(x as f32 + 0.5, y as f32 + 0.5));
                let i = ((y * width + shape * w + x) * 4) as usize;
                data[i..i + 4].copy_from_slice(&[222, 232, 255, (a * 255.0) as u8]);
            }
        }
    }
    Image::new(
        Extent3d {
            width,
            height: h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}

/// The unit quad of the shape `shape`: [`super::mesh::quad_mesh`] over that shape's cell.
pub(super) fn quad(shape: u8) -> Mesh {
    let (u0, u1) = (
        f32::from(shape) / f32::from(SHAPES),
        f32::from(shape + 1) / f32::from(SHAPES),
    );
    let mut m = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    m.insert_attribute(
        Mesh::ATTRIBUTE_POSITION,
        vec![
            [-0.5, -0.5, 0.0],
            [0.5, -0.5, 0.0],
            [0.5, 0.5, 0.0],
            [-0.5, 0.5, 0.0],
        ],
    );
    m.insert_attribute(
        Mesh::ATTRIBUTE_UV_0,
        vec![[u0, 1.0], [u1, 1.0], [u1, 0.0], [u0, 0.0]],
    );
    m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 4]);
    m.insert_indices(Indices::U32(vec![0, 1, 2, 0, 2, 3]));
    m
}

/// Where the quad of a strike `yards` off stands for an eye at `eye`: at the strike's bearing
/// (`toward`, a unit vector along the ground), upright and facing the eye, from a little under
/// the horizon up to where the cloud base is seen at that distance, half as wide as tall.
pub(super) fn place(eye: Vec3, toward: Vec3, yards: f32) -> (Vec3, Quat, Vec3) {
    let top = (CLOUDS / yards.max(1.0)).atan().min(TOP);
    let (lo, hi) = (FOOT.tan(), top.tan());
    let height = DIST * (hi - lo);
    (
        eye + toward * DIST + Vec3::Y * (DIST * 0.5 * (hi + lo)),
        // The quad's +Z looks back at the eye.
        Quat::from_rotation_y((-toward.x).atan2(-toward.z)),
        Vec3::new(0.5 * height, height, 1.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every shape runs from the cell's top to its bottom without a gap, inside the cell, and no
    /// two shapes are alike.
    #[test]
    fn a_channel_runs_from_the_cloud_to_the_ground() {
        let (w, h) = (CELL.0 as f32, CELL.1 as f32);
        let mut firsts = Vec::new();
        for shape in 0..u32::from(SHAPES) {
            let c = channel(shape);
            let main: Vec<_> = c.iter().filter(|s| s.share == 1.0).collect();
            assert_eq!(main.len(), 24);
            assert_eq!(main[0].from.y, 0.0);
            assert!((main[23].to.y - h).abs() < 1e-3);
            for pair in main.windows(2) {
                assert_eq!(pair[0].to, pair[1].from);
            }
            assert!(main
                .iter()
                .all(|s| s.from.x >= 0.2 * w && s.from.x <= 0.8 * w));
            assert!(
                c.len() > 24 + 12,
                "three branches of five stretches and more"
            );
            assert!(c.iter().all(|s| s.share > 0.0 && s.share <= 1.0));
            firsts.push(main[12].from.x);
        }
        firsts.sort_by(f32::total_cmp);
        firsts.dedup();
        assert_eq!(firsts.len(), usize::from(SHAPES));
    }

    /// The light is full on the channel, gone a hand's breadth beside it and at the cell's sides,
    /// and the texture holds one such channel in each quarter.
    #[test]
    fn the_texture_holds_a_bright_line_in_each_cell() {
        let c = channel(0);
        let mid = c[12];
        let on = (mid.from + mid.to) * 0.5;
        assert!(glow(&c, on) > 0.95);
        assert!(glow(&c, Vec2::new(0.5, on.y)) < 0.01);
        assert!(glow(&c, Vec2::new(CELL.0 as f32 - 0.5, on.y)) < 0.01);
        let image = channels();
        let data = image.data.as_ref().expect("the texture has its pixels");
        let (w, h) = CELL;
        let width = w * u32::from(SHAPES);
        for shape in 0..u32::from(SHAPES) {
            let row = (h / 2 * width + shape * w) as usize * 4;
            let alphas: Vec<u8> = (0..w as usize).map(|x| data[row + x * 4 + 3]).collect();
            assert!(*alphas.iter().max().unwrap() > 200, "shape {shape}");
            assert_eq!(alphas[0], 0);
            assert_eq!(alphas[w as usize - 1], 0);
        }
    }

    /// A far strike's channel is low and small, a near one's tall; both stand upright at the
    /// strike's bearing and face the eye.
    #[test]
    fn the_quad_stands_at_the_strike_s_bearing() {
        let eye = Vec3::new(10.0, 50.0, -20.0);
        let toward = Vec3::new(0.6, 0.0, -0.8);
        let (far_at, rot, far) = place(eye, toward, 2600.0);
        let (near_at, _, near) = place(eye, toward, 150.0);
        assert!(near.y > 5.0 * far.y && (far.x - 0.5 * far.y).abs() < 1e-6);
        // The top at the cloud base's elevation, the foot a little under the horizon.
        let top = (far_at.y + 0.5 * far.y - eye.y) / DIST;
        assert!((top - (CLOUDS / 2600.0)).abs() < 1e-4);
        assert!(far_at.y - 0.5 * far.y < eye.y && near_at.y > far_at.y);
        let flat = Vec3::new(far_at.x - eye.x, 0.0, far_at.z - eye.z);
        assert!((flat - toward * DIST).length() < 1e-4);
        assert!(
            ((rot * Vec3::Z) + toward).length() < 1e-5,
            "it faces the eye"
        );
        assert!(((rot * Vec3::Y) - Vec3::Y).length() < 1e-6, "upright");
    }
}
