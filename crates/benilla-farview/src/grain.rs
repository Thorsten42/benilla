//! The rock grain far cliffs carry under the `cliffDetail` option. A far tile's picture is taken
//! from above, so a steep wall gets its right colour but smeared along the fall; this grey pattern,
//! laid on from the side, gives it back some structure. Computed, so no asset file is needed.

use crate::colour::Picture;

/// The pattern's edge in pixels.
pub const GRAIN_SIZE: usize = 256;

/// Layers of ridges, each at twice the frequency of the one before and [`FADE`] of its strength.
const OCTAVES: u32 = 5;
const FADE: f32 = 0.6;

/// A seamless grey pattern of mean one half, so its smaller mips fade it out: bent ridges, half
/// their height and half the light on them from above. Its rows are heights.
pub fn rock_grain() -> Picture {
    let ridges = normalized(
        (0..GRAIN_SIZE * GRAIN_SIZE)
            .map(|i| {
                let (y, x) = (i / GRAIN_SIZE, i % GRAIN_SIZE);
                let [u, v] = [x, y].map(|p| p as f32 / GRAIN_SIZE as f32);
                // The bend hides the lattice.
                let bend = |seed: u32| {
                    0.06 * gradient_noise(u, v, 4, 4, seed)
                        + 0.03 * gradient_noise(u, v, 8, 8, seed + 1)
                };
                let (u, v) = (u + bend(100), v + bend(200));
                (0..OCTAVES)
                    .map(|o| {
                        let n = gradient_noise(u, v, 5 << o, 4 << o, o);
                        (1.0 - 2.0 * n.abs()) * FADE.powi(o as i32)
                    })
                    .sum()
            })
            .collect(),
    );
    let light = normalized(
        (0..ridges.len())
            .map(|i| {
                let at = |dy: usize| {
                    let y = (i / GRAIN_SIZE + dy) % GRAIN_SIZE;
                    ridges[y * GRAIN_SIZE + i % GRAIN_SIZE]
                };
                at(GRAIN_SIZE - 1) - at(1)
            })
            .collect(),
    );
    let both = normalized(ridges.iter().zip(&light).map(|(r, l)| r + l).collect());
    let level0 = both
        .iter()
        .flat_map(|v| {
            let grey = ((0.5 + v / 5.0) * 255.0).round().clamp(0.0, 255.0) as u8;
            [grey, grey, grey, 255]
        })
        .collect();
    Picture::with_mips(GRAIN_SIZE, level0)
}

/// The values moved and scaled to mean 0 and standard deviation 1.
fn normalized(mut values: Vec<f32>) -> Vec<f32> {
    let count = values.len() as f32;
    let mean = values.iter().sum::<f32>() / count;
    let spread = (values.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / count).sqrt();
    for v in &mut values {
        *v = (*v - mean) / spread;
    }
    values
}

/// Gradient noise about 0 that repeats after 1 in `u` and `v`, over `across` by `up` cells.
fn gradient_noise(u: f32, v: f32, across: u32, up: u32, seed: u32) -> f32 {
    let (x, y) = (u * across as f32, v * up as f32);
    let (cx, cy) = (x.floor(), y.floor());
    let (fx, fy) = (x - cx, y - cy);
    let at = |dx: i32, dy: i32| {
        let cell = |c: f32, d: i32, n: u32| (c as i32 + d).rem_euclid(n as i32) as u32;
        let turn = hash(cell(cx, dx, across), cell(cy, dy, up), seed) * std::f32::consts::TAU;
        turn.cos() * (fx - dx as f32) + turn.sin() * (fy - dy as f32)
    };
    let ease = |t: f32| t * t * t * (t * (6.0 * t - 15.0) + 10.0);
    let row = |dy: i32| at(0, dy) + (at(1, dy) - at(0, dy)) * ease(fx);
    row(0) + (row(1) - row(0)) * ease(fy)
}

/// A fixed pseudo-random value, 0 to 1, for a lattice point.
fn hash(x: u32, y: u32, seed: u32) -> f32 {
    let mut h = x
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add(y.wrapping_mul(0x85EB_CA77))
        .wrapping_add(seed.wrapping_mul(0xC2B2_AE3D));
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    (h ^ (h >> 15)) as f32 / u32::MAX as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grain_is_seamless_and_neutral_on_average() {
        let grain = rock_grain();
        let px = |x: usize, y: usize| i32::from(grain.levels[0][(y * GRAIN_SIZE + x) * 4]);
        let last = GRAIN_SIZE - 1;
        let step = |a: i32, b: i32| (a - b).abs();
        // The step across the seam is no larger than the steps inside.
        let inside = (0..GRAIN_SIZE)
            .flat_map(|i| (0..last).map(move |j| (i, j)))
            .map(|(i, j)| step(px(j, i), px(j + 1, i)).max(step(px(i, j), px(i, j + 1))))
            .max();
        let across = (0..GRAIN_SIZE)
            .map(|i| step(px(0, i), px(last, i)).max(step(px(i, 0), px(i, last))))
            .max();
        assert!(across <= inside, "{across:?} {inside:?}");
        let mean = i32::from(grain.levels.last().expect("levels")[0]);
        assert!((mean - 128).abs() <= 3, "{mean}");
    }
}
