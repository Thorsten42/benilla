//! tortoise: the second moon in the zone's air, with the mist on.
//!
//! Deviation (tortoise): Turtle's client draws its blue disc in one colour over every sky, a hard
//! cyan spot over the Searing Gorge's red. Seen through red air a moon's light comes redder, and
//! the air shines before it; a blue sky and a dark one leave it as Turtle has it.

use bevy::prelude::*;

use benilla_assets::{quant255, quantize};

use super::MOON02_COLOR;
use crate::lighting::WowLighting;

/// What the disc is drawn with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Seen {
    pub(super) color: Color,
    /// How much of the sky behind it is gone, and how bright it is for that share.
    pub(super) alpha: f32,
    pub(super) bright: f32,
}

/// The heights of the sky's rings over the horizon, in degrees, from the horizon's fog up to the
/// zenith (`sky.wesl`).
const RINGS: [f32; 6] = [0.0, 1.8, 3.7, 9.8, 16.8, 90.0];
/// What red air leaves of white light.
const REDDENED: [f32; 3] = [1.0, 0.8, 0.66];

/// The sky's own colour at a height whose sine is `up`.
fn sky_at(light: &WowLighting, up: f32) -> Vec3 {
    let s = &light.sky;
    let rings = [light.fog_color, s[4], s[3], s[2], s[1], s[0]].map(Vec3::from);
    let at = up.clamp(0.0, 1.0).asin().to_degrees();
    let i = RINGS[1..5].iter().take_while(|&&r| r <= at).count();
    rings[i].lerp(rings[i + 1], (at - RINGS[i]) / (RINGS[i + 1] - RINGS[i]))
}

/// The second moon at a height whose sine is `up`, through `air`; without air it is Turtle's.
pub(super) fn seen(air: Option<&WowLighting>, up: f32) -> Seen {
    let red = air.map_or(0.0, |light| {
        let sky = sky_at(light, up);
        (2.0 * (sky.x - sky.z)).clamp(0.0, 1.0)
    });
    if red == 0.0 {
        return Seen {
            color: MOON02_COLOR,
            alpha: 1.0,
            bright: 1.0,
        };
    }
    let c = MOON02_COLOR.to_srgba();
    let left = Vec3::ONE.lerp(Vec3::from(REDDENED), red);
    let [r, g, b] = quant255([c.red * left.x, c.green * left.y, c.blue * left.z]);
    Seen {
        color: Color::srgb(r, g, b),
        alpha: quantize(1.0 - 0.6 * red, 255.0),
        bright: quantize(1.0 + 0.9 * red, 255.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn under(sky: [[u8; 3]; 5]) -> WowLighting {
        WowLighting {
            sky: sky.map(|c| c.map(|v| f32::from(v) / 255.0)),
            ..default()
        }
    }

    #[test]
    fn red_air_takes_the_blue_out_of_the_second_moon() {
        let up = 25f32.to_radians().sin();
        // Searing Gorge at 20:41.
        let gorge = under([
            [190, 109, 161],
            [165, 74, 45],
            [203, 77, 15],
            [252, 96, 10],
            [255, 110, 20],
        ]);
        let moon = seen(Some(&gorge), up);
        assert!(moon.alpha < 0.6 && moon.bright > 1.5, "{moon:?}");
        let c = moon.color.to_srgba();
        assert!(c.blue < 0.75 * c.red, "{moon:?}");
        // Dun Morogh at 23:00 keeps Turtle's, and so does every sky without the mist.
        let night = under([
            [3, 16, 30],
            [18, 52, 66],
            [51, 87, 112],
            [51, 159, 175],
            [30, 143, 182],
        ]);
        assert_eq!(seen(Some(&night), up), seen(None, up));
        assert_eq!(seen(None, up).color, MOON02_COLOR);
    }

    #[test]
    fn the_sky_runs_from_ring_to_ring() {
        let light = under([[10; 3], [20; 3], [30; 3], [40; 3], [50; 3]]);
        let at = |degrees: f32| sky_at(&light, degrees.to_radians().sin()).x * 255.0;
        for (degrees, want) in [
            (0.0, 0.0),
            (1.8, 50.0),
            (6.75, 35.0),
            (16.8, 20.0),
            (90.0, 10.0),
        ] {
            assert!(
                (at(degrees) - want).abs() < 0.1,
                "{degrees}: {}",
                at(degrees)
            );
        }
    }
}
