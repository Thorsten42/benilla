//! tortoise: the colours a low sun gives a cloud, one rule for the sky's own clouds
//! (`crate::clouds`) and the seas of cloud round the peaks (`crate::cloud_banks`), so the two
//! belong to one sky.
//!
//! The reference's clouds are one dark orange at sundown, which turns to khaki over a sky that is
//! still blue. Where the sky's low rings are warm and the ring over them is not, a cloud takes the
//! low rings' colour on the side of the light and the blue one's in the shade. Under a sky that is
//! red to the top, Searing Gorge's at every hour, the reference's clouds burn yellow, which broken
//! up into shapes looks like flames: most of that gives way to the sky's own reds.

use super::WowLighting;

/// What the hour does to a cloud.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Evening {
    /// The colour of the side to the light, and of the shade.
    pub(crate) lit: [f32; 3],
    pub(crate) shade: [f32; 3],
    /// How far the hour has come to them, 0 (day, night, rain) to 1; [`RED_SKY`] under a red sky.
    pub(crate) much: f32,
}

/// [`Evening::much`] under a sky that is red to the top.
const RED_SKY: f32 = 0.85;

impl Evening {
    pub(crate) fn of(light: &WowLighting) -> Self {
        Self::from_sky([light.sky[1], light.sky[2], light.sky[3]], light.storm_bcc)
    }

    /// From the sky's rings at 17, 10 and 4 degrees in a `storm` of 0 to 1.
    fn from_sky([high, low, rim]: [[f32; 3]; 3], storm: f32) -> Self {
        let warm = (2.0 * (low[0] - low[2])).clamp(0.0, 1.0);
        let over = 4.0 * (high[2] - high[0]);
        let over = over.clamp(0.0, 1.0).max(RED_SKY * (-over).clamp(0.0, 1.0));
        let white = low[0].max(low[1]).max(low[2]);
        let mut out = Self {
            much: warm * over * (1.0 - 2.0 * storm).clamp(0.0, 1.0),
            ..Self::default()
        };
        for i in 0..3 {
            let glow = 0.62 * low[i] + 0.38 * rim[i];
            out.lit[i] = (0.62 * glow + 0.37 * white).min(1.0);
            out.shade[i] = (0.52 * high[i] + 0.34 * low[i] + 0.05 * white).min(1.0);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sky(rings: [[u8; 3]; 3], storm: f32) -> Evening {
        Evening::from_sky(rings.map(|c| c.map(|v| f32::from(v) / 255.0)), storm)
    }

    #[test]
    fn only_a_warm_rim_under_a_blue_sky_is_an_evening() {
        // Dun Morogh at 20:42, at noon and at 23:00.
        let dusk = [[40, 125, 165], [246, 128, 110], [249, 180, 107]];
        let e = sky(dusk, 0.0);
        assert!(e.much > 0.95, "{e:?}");
        assert!(e.lit[0] > e.lit[2] + 0.2 && e.shade[2] > e.shade[0]);
        assert_eq!(
            sky([[114, 208, 255], [173, 242, 255], [234, 255, 255]], 0.0).much,
            0.0
        );
        assert!(sky([[18, 52, 66], [51, 87, 112], [51, 159, 175]], 0.0).much < 0.01);
        // Searing Gorge's sky is red at every hour, and its clouds are of its reds.
        let red = sky([[165, 74, 45], [203, 77, 15], [252, 96, 10]], 0.0);
        assert!((red.much - RED_SKY).abs() < 1.0e-5, "{red:?}");
        assert!(red.lit[0] > red.lit[1] && red.lit[1] > red.lit[2] && red.lit[0] > red.shade[0]);
        // Rain is grey.
        assert_eq!(sky(dusk, 0.6).much, 0.0);
    }
}
