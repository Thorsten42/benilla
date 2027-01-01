//! tortoise: the mist, the air between the eye and what it sees. 1.12's fog is one straight line
//! by distance, the same at every height. This one lies: a layer is full up to a base height and
//! thins out above it, so valleys, tree trunks and the feet of mountains sink into it while peaks
//! stand clear, and it turns warm towards the sun.
//!
//! How much of a layer lies between two points has a closed form, so there is no stepping, no noise
//! and no flicker. `air.wesl` draws it in every world shader from the rows [`Air::rows`] packs.
//! The broad layer and the low sheet do not lie evenly: banks drift through them
//! ([`crate::drift`]), so a view opens and closes again.
//!
//! The layers come from the zone's own light ([`Zone::layers`]), so every zone has them, or from a
//! player's own table ([`Table`]). Colours are 1.12's gamma values, heights and distances yards.

use std::f32::consts::{LOG2_E, PI};

use crate::drift::{self, Banks};

/// The mist one sees: the zone's fog colour, from the eye on.
pub const BROAD: usize = 0;
/// The light round the sun.
pub const GLOW: usize = 1;
/// What pales the farthest mountains to their tops; it starts far out.
pub const FAR: usize = 2;
/// A sheet of its own low over water and marsh, in the zones that have one.
pub const LOW: usize = 3;
/// How many layers there are.
pub const LAYERS: usize = 4;

/// The `vec4` rows of `air.wesl`'s `Air`: six of the whole mist, three for each layer, then one
/// for each wave of the banks. The last is none of the mist's: the view the water mirrors, which
/// the packer fills in ([`MIRROR_ROW`]).
pub const ROWS: usize = MIRROR_ROW + 1;
/// The mirrored view's row, `air.wesl`'s `Air::mirror`.
pub const MIRROR_ROW: usize = CLOUDS_AT + drift::CLOUD_ROWS + 4;
/// The first of the small clouds' rows; four more follow them, how the clouds count.
pub const CLOUDS_AT: usize = BANK_ROWS + drift::WAVES;
/// The first of the banks' rows.
const BANK_ROWS: usize = 6 + 3 * LAYERS;

/// How a layer lies above the valley floor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Height {
    /// It is full up to here, measured from the floor.
    pub base: f32,
    /// Above it, it thins out to a third over this many yards.
    pub fade: f32,
}

/// One layer of the mist.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Layer {
    /// Its optical depth per yard where it is full.
    pub density: f32,
    /// The distance from the eye it begins at.
    pub start: f32,
    /// The most of a surface it ever hides, 0 to 1.
    pub limit: f32,
    /// Its colour away from the sun.
    pub shade: [f32; 3],
    /// The light it catches, added towards the sun.
    pub sun: [f32; 3],
    /// How much of that light it scatters.
    pub strength: f32,
    /// How narrowly it scatters forward, the Henyey-Greenstein factor: 0 evenly, towards 1 a halo.
    pub focus: f32,
}

/// The whole mist of a place at an hour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layers {
    /// The height of the broad, the glow and the far layer.
    pub high: Height,
    /// The height of the low one.
    pub low: Height,
    pub of: [Layer; LAYERS],
    /// How unevenly the broad layer and the low sheet lie: the spread of the banks that drift
    /// through them ([`crate::drift`]), against the layers' own thickness. 0 is an even mist.
    pub banks: f32,
}

/// A table's hour that names no banks of its own: the rule's stand.
const RULE_S_BANKS: f32 = -1.0;

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| mix(a[i], b[i], t))
}

/// How far the strongest pink or violet goes towards grey.
const GREY_SHARE: f32 = 0.75;

/// A colour of the air whose pink or violet goes towards the grey of its own brightness, by
/// `share`. Violet is what red and blue have in common over the green, so greens, oranges and
/// blues stay as they are. Teldrassil's morning, pink in the light tables and violet in a fog
/// table, stood as one shining wall of colour over the sea, with grey clouds before it.
pub fn greyed(c: [f32; 3], share: f32) -> [f32; 3] {
    let top = c[0].max(c[1]).max(c[2]);
    let violet = c[0].min(c[2]) - c[1];
    if top <= 0.0 || violet <= 0.0 {
        return c;
    }
    let grey = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
    let t = GREY_SHARE * share.clamp(0.0, 1.0) * smooth(0.04, 0.3, violet / top);
    c.map(|v| mix(v, grey, t))
}

fn smooth(from: f32, to: f32, v: f32) -> f32 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Height {
    fn lerp(self, to: Self, t: f32) -> Self {
        Self {
            base: mix(self.base, to.base, t),
            fade: mix(self.fade, to.fade, t),
        }
    }
}

impl Layer {
    /// Where only one of the two has the layer, its look is that one's from the first step on.
    fn lerp(self, to: Self, t: f32) -> Self {
        let density = mix(self.density, to.density, t);
        let t = if density > 0.0 {
            to.density * t / density
        } else {
            t
        };
        Self {
            density,
            start: mix(self.start, to.start, t),
            limit: mix(self.limit, to.limit, t),
            shade: mix3(self.shade, to.shade, t),
            sun: mix3(self.sun, to.sun, t),
            strength: mix(self.strength, to.strength, t),
            focus: mix(self.focus, to.focus, t),
        }
    }

    /// The share of [`Self::sun`] it scatters evenly, the angle's part left out.
    fn scatter(&self) -> f32 {
        self.strength * (1.0 - self.focus * self.focus) / (4.0 * PI)
    }
}

impl Layers {
    /// The mist `t` of the way to `to`.
    pub fn lerp(&self, to: &Self, t: f32) -> Self {
        Self {
            high: self.high.lerp(to.high, t),
            low: self.low.lerp(to.low, t),
            of: std::array::from_fn(|i| self.of[i].lerp(to.of[i], t)),
            banks: mix(self.banks, to.banks, t),
        }
    }

    /// A table's hour with the `rule`'s banks where it names none.
    fn with_banks_of(mut self, rule: &Self) -> Self {
        if self.banks < 0.0 {
            self.banks = rule.banks;
        }
        self
    }

    /// The same mist with its pink and violet turned towards grey ([`greyed`]).
    pub fn greyed(mut self) -> Self {
        for layer in &mut self.of {
            layer.shade = greyed(layer.shade, 1.0);
            layer.sun = greyed(layer.sun, 1.0);
        }
        self
    }

    /// The same mist by night, when it is to meet the sky: every layer's own colour goes
    /// [`MEET_SKY`] of the way to the `horizon`'s colour, the scene's own fog colour that the far
    /// land ends in, by how far it is `night`.
    /// A zone's fog colour made brighter, or a table's hour from other data than the sky's, left
    /// far land standing pale before a darker sky of another hue, with a line where the two met.
    pub fn meet_sky(mut self, horizon: [f32; 3], night: f32, share: f32) -> Self {
        let t = (share * night).clamp(0.0, 1.0);
        for layer in &mut self.of {
            layer.shade = mix3(layer.shade, horizon, t);
        }
        self
    }

    /// The same mist at a low sun, when it is to meet the sky: the far haze and the glow go
    /// `share` of the way to the sky's `ring`, the colour that stands over the horizon,
    /// the two near layers half as far, and what the light adds towards the sun goes with them.
    /// The zone's fog colour, a yellow light on it and the ring over it lay on each other as
    /// stripes: green, teal, orange.
    pub fn meet_dusk(mut self, ring: [f32; 3], share: f32) -> Self {
        let t = share.clamp(0.0, 1.0);
        for (i, layer) in self.of.iter_mut().enumerate() {
            let t = if i == 1 || i == 2 { t } else { 0.45 * t };
            layer.shade = mix3(layer.shade, ring, t);
            layer.sun = mix3(layer.sun, ring, t);
        }
        self
    }

    /// The same mist with haze at the feet of far mountains, by `share`: the far layer begins at
    /// [`FOOT_START`] at the latest and is [`FOOT_DENSITY`] times as thick, and by `day` its colour
    /// goes two thirds of the way to a pale grey-blue. With [`FOOT_FADE`] a cliff two miles off pales from its
    /// foot up while the peaks behind stand clear over it; a table's far layer that began at three
    /// thousand yards and paled whole mountains alike left such cliffs bare.
    pub fn footed(mut self, share: f32, day: f32) -> Self {
        let share = share.clamp(0.0, 1.0);
        let far = &mut self.of[FAR];
        far.start = mix(far.start, far.start.min(FOOT_START), share);
        far.density *= mix(1.0, FOOT_DENSITY, share);
        let t = 0.66 * share * day.clamp(0.0, 1.0);
        let pale = |c: [f32; 3]| {
            let grey = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
            mix3(c, [0.92 * grey, 1.0 * grey, 1.06 * grey], t).map(|v| v.min(1.0))
        };
        far.shade = pale(far.shade);
        far.sun = pale(far.sun);
        self
    }

    /// The same mist for a frame that 1.12's full-screen glow of this `weight` goes over: it adds
    /// the square of the blurred picture, so a land full of mist would shine by itself. The light
    /// round the sun keeps it.
    pub fn under_glow(mut self, weight: f32) -> Self {
        for layer in &mut self.of {
            // The root of `x + weight * x * x = shade`, with digits left at no weight.
            layer.shade = layer
                .shade
                .map(|c| 2.0 * c / (1.0 + (1.0 + 4.0 * weight.max(0.0) * c).sqrt()));
        }
        self
    }
}

/// Where the far haze begins at the latest, yards, and how much thicker than its own it is
/// ([`Layers::footed`]).
pub const FOOT_START: f32 = 900.0;
pub const FOOT_DENSITY: f32 = 2.4;
/// The height over which that haze thins out to a third, yards, in [`FAR_FADE`]'s place.
pub const FOOT_FADE: f32 = 650.0;

/// How far the mist's colour goes to the sky's by night ([`Layers::meet_sky`]).
pub const MEET_SKY: f32 = 0.85;

/// The sine of the angle over the horizon at which the mist before the open sky has thinned to
/// 1/e by day: two degrees, the ground's own end, over which the sky keeps its glow.
pub const VEIL_DAY: f32 = 0.035;

/// The same by night: seven degrees. A night's clouds have no glow to keep and may be of quite
/// another colour than the mist, which then lay under them as a pale band with an edge.
pub const VEIL_NIGHT: f32 = 0.12;

/// How high the mist stands before the open sky ([`Air::veil`]) by how far it is `night`, or by
/// how much of a low sun's meeting ([`Layers::meet_dusk`]) there is.
pub fn veil(night: f32, by_night: f32, dusk: f32) -> f32 {
    let night = VEIL_DAY + (by_night - VEIL_DAY) * night.clamp(0.0, 1.0);
    night.max(VEIL_DAY + (VEIL_DUSK - VEIL_DAY) * dusk.clamp(0.0, 1.0))
}

/// How far the mist's colour goes to the sky's at a low sun ([`Layers::meet_dusk`]).
pub const MEET_DUSK: f32 = 0.85;

/// [`VEIL_DAY`] at a low sun: high enough to stand before the sky's rim in the fog colour, which
/// is two degrees high.
pub const VEIL_DUSK: f32 = 0.1;

/// How low the sun stands, from the sine of its height: 1 round sunrise and sunset, 0 by day and
/// by night.
pub fn dusk(sun_height: f32) -> f32 {
    smooth(0.66, 0.25, sun_height) * smooth(-0.17, -0.05, sun_height)
}

/// What is left of the small clouds' spread by full night. A window is read where a way ends, so
/// land behind may have less mist than the land before it; by day that is a clearing, by night
/// the dark land in it stood as a black band with an edge behind a pale meadow.
pub const PUFFS_NIGHT: f32 = 0.4;

/// The paces, in yards a second, between which a traveller leaves the small clouds behind, and
/// what is left of them past the second: a run is 7, a fast mount 14, a flight 32.
const PASSING: (f32, f32) = (9.0, 30.0);
const PASSED: f32 = 0.15;

/// How much of the small clouds shows to someone travelling at `pace` yards a second. A look meets
/// them at a few set distances from the eye, a few hundred yards; on a flight each of those places
/// crosses a cloud in some seconds, in every direction at once, and the whole mist raced. As they
/// go their share becomes the mist's mean, and the wide banks still pass.
pub fn puffs_passed(pace: f32) -> f32 {
    let t = ((pace - PASSING.0) / (PASSING.1 - PASSING.0)).clamp(0.0, 1.0);
    1.0 - (1.0 - PASSED) * t * t * (3.0 - 2.0 * t)
}

/// The share of the small clouds' spread that is drawn by how far it is `night`.
pub fn puffs_kept(night: f32) -> f32 {
    1.0 + (PUFFS_NIGHT - 1.0) * night.clamp(0.0, 1.0)
}

/// How far it is night, from the height of the sun: 0 with the sun up, 1 once it stands well
/// under the horizon.
pub fn night(sun_height: f32) -> f32 {
    smooth(0.05, -0.12, sun_height)
}

/// How much of its glow the mist takes from a moon whose height over the horizon has the sine
/// `height`: none from a moon that has set, all of it from five degrees up. The glow turns to the
/// moon at 22:10 and leaves it at 04:40, while the moon itself stands over the horizon from about
/// 22:20 to 03:30 only, and a set moon shone through the land as a pale ball.
pub fn moon_up(height: f32) -> f32 {
    smooth(0.0, 0.087, height)
}

/// What a zone's light tells about its air.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zone {
    /// Its fog colour.
    pub fog: [f32; 3],
    /// Its sunlight.
    pub sunlight: [f32; 3],
    /// The height of the sun over the horizon, the sine of the angle; below 0 it is night.
    pub sun_height: f32,
    /// 0 in clear weather to 1 in a storm.
    pub storm: f32,
    /// How much hangs in the air here: 1 the usual, more in a marsh, less on a windy plain.
    pub thick: f32,
    /// How high it stands: 1 the usual, more between tall trees.
    pub tall: f32,
    /// Whether a low sheet lies here, 0 to 1.
    pub low: f32,
}

/// The broad layer's depth per yard: 450 yards of it leave half of what lies behind.
const BROAD_DENSITY: f32 = 0.0015;
/// How fast the mist thins out above the valley floor.
const FADE: f32 = 100.0;
/// The same for the far layer, which pales whole mountains.
const FAR_FADE: f32 = 1000.0;
/// A storm's rain thickens the air to this many times.
const STORM_DENSITY: f32 = 2.5;
/// The banks' spread where the usual hangs in the air, what twice as much adds to it, and what a
/// low sheet adds: mist drifts in banks most over marsh, old forest and a misty coast, least on a
/// dry plain in the wind.
const BANKS: (f32, f32, f32) = (0.6, 0.1, 0.1);
/// The most the rule spreads them: a view through a few hundred yards of mist then opens about
/// every six minutes for a good minute.
const MOST_BANKS: f32 = 0.75;

/// How much of the banks and the clear spells a `storm` (0 to 1) leaves: in rain and snow the
/// mist lies thick and even and nothing opens, and they are gone when the weather is four tenths
/// of a storm. It is fine weather in which mist drifts away.
pub fn calm(storm: f32) -> f32 {
    smooth(0.4, 0.0, storm)
}

/// What a storm leaves of the small clouds' spread ([`Puffs`]). With none the thick mist of a
/// storm was one still grey, whatever wind drove it.
pub const STORM_PUFFS: f32 = 0.5;
/// The least of their thickness the near layers and the far one keep in a window by a full storm:
/// wisps are thinner than the mist about them, and nothing clears.
pub const STORM_SHUT: (f32, f32) = (0.5, 0.8);
/// What a full storm leaves of [`Puffs::tone`]: its mist is thick and pale, and a cloud a valley
/// wide in fine weather's tone made the whole far land flare and darken as it passed.
pub const STORM_TONE: f32 = 0.3;

impl Zone {
    /// The rule: the mist a zone's own colours give.
    pub fn layers(&self) -> Layers {
        // The low sun of morning and evening, when the mist is thickest and catches the most light.
        let low_sun = dusk(self.sun_height);
        let night = night(self.sun_height);
        let clear = 1.0 - self.storm;
        // 1.12's sunlight is a full orange all day long; the mist takes it paler the higher the
        // sun stands, or noon would glow like the evening.
        let pale = 0.35 + 0.45 * smooth(0.1, 0.8, self.sun_height);
        let sun = mix3(self.sunlight, [1.0, 0.97, 0.90], pale * (1.0 - night));
        let bright = |by: f32| self.fog.map(|c| 1.0 - (1.0 - c).powf(by));
        let banks = BANKS.0 + BANKS.1 * self.thick.max(0.01).log2() + BANKS.2 * self.low;
        Layers {
            banks: banks.clamp(0.0, MOST_BANKS),
            high: Height {
                base: 0.0,
                fade: FADE * self.tall,
            },
            low: Height {
                base: 0.0,
                fade: 0.5 * FADE,
            },
            of: [
                Layer {
                    density: BROAD_DENSITY * self.thick * mix(1.0, STORM_DENSITY, self.storm),
                    start: 0.0,
                    limit: mix(mix(0.7, 0.92, low_sun), 0.82, night).max(self.storm),
                    shade: bright(1.3),
                    sun,
                    strength: mix(0.8, 0.4, night) * clear,
                    focus: mix(0.7, 0.45, low_sun),
                },
                Layer {
                    density: 0.00005,
                    start: 100.0,
                    limit: 0.7,
                    shade: bright(1.6),
                    sun: mix3(sun, [1.0, 0.97, 0.90], 0.5),
                    strength: mix(1.5, 3.0, low_sun) * clear,
                    focus: 0.88,
                },
                Layer {
                    density: 0.0004,
                    start: 1000.0,
                    limit: 1.0,
                    // The dark forests with a sheet of their own keep dark mountains behind it.
                    shade: bright(mix(1.9, 1.1, self.low)),
                    sun: mix3(sun, self.fog, 0.4),
                    strength: 1.0 * clear,
                    focus: 0.2,
                },
                Layer {
                    density: 0.003 * self.low,
                    start: 0.0,
                    limit: 1.0,
                    shade: mix3(bright(1.3), [0.55, 0.55, 0.57], 0.6),
                    sun,
                    strength: 0.4 * clear,
                    focus: 0.4,
                },
            ],
        }
    }
}

/// The mist as one frame draws it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Air {
    pub layers: Layers,
    /// The height of the valley floor the layers lie on, in the world's own heights.
    pub floor: f32,
    /// A multiple of the broad layer's and the low sheet's density, the player's setting.
    pub density: f32,
    /// The same for the glow and the far layer.
    pub haze: f32,
    /// How far the layers' base sinks to a surface that lies under it, 0 to 1: at 1 the mist lies
    /// on the lowland one looks down on from a hill, at 0 everything under the base is full of it.
    pub sink: f32,
    /// The height the eye stands over what it looks at in which the far layer thins out to a
    /// third; 0 leaves it alone.
    pub drop: f32,
    /// How much of the haze lies at the feet of far mountains ([`Layers::footed`]), 0 to 1.
    pub foot: f32,
    /// The yards over which the broad layer and the low sheet set in: the first yards of a way
    /// count for little, so what stands close keeps its colours and the mist is a wall farther
    /// out, where 0 has it begin at full thickness before the eye ([`eased`]).
    pub near: f32,
    /// Where the banks are that drift through the broad layer and the low sheet.
    pub banks: Banks,
    /// How much of [`Layers::banks`] is drawn, the player's dial: 0 stills the mist, 1 is all.
    pub drift: f32,
    /// The small clouds in the banks.
    pub puffs: Puffs,
    /// How fine the weather is, 1 to 0 ([`calm`]): the clear spells' share. In rain nothing clears.
    pub fair: f32,
    /// The unit vector to the sun or the moon.
    pub toward: [f32; 3],
    /// How much mist lies before the open sky, as a distance.
    pub sky: f32,
    /// How high that mist stands before the open sky: the sine of the angle over the horizon at
    /// which it has thinned to 1/e ([`veil`]). 0 is the day's [`VEIL_DAY`].
    pub veil: f32,
    /// Where the world ends: from the first, in yards before the eye's plane, every surface fades
    /// into the sky behind it; the second, in yards from the eye, is where it is gone.
    pub ends: (f32, f32),
}

/// The small clouds that drift through the mist beside the banks ([`drift::octaves`]), a few
/// hundred yards across with ragged edges: a view shows thick and thin side by side, and where
/// they are thinnest a window opens in every layer, through which the land stands nearly clear.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Puffs {
    /// Their spread against the banks' own; 0 is none.
    pub spread: f32,
    /// How much lighter a thick cloud is than the mist's own colour, and darker a thin one.
    pub tone: f32,
    /// The least of their thickness the two near layers keep in a window.
    pub near: f32,
    /// The least the far layer and the glow keep in one.
    pub far: f32,
    /// The clouds' height under which a window is open, and the height from which it is shut,
    /// in spreads of the field.
    pub open: (f32, f32),
    /// The same for the far layer and the glow, whose clouds are the size of a valley: wider
    /// apart, as far haze has no edges.
    pub far_open: (f32, f32),
    /// How much of a far window the glow round the sun takes part in: all of it, and an evening's
    /// horizon is blotched.
    pub glow: f32,
    /// How much thicker than the layers' own the mist is where the clouds stand shut. 0 is what
    /// keeps the mist's mean: what the windows take away the clouds between them carry, so the
    /// mist is no thinner on the whole and a way nobody sees a cloud on is the mist without them.
    pub thick: f32,
    /// The yards of a way's length in the two near layers, on the map, over which its clouds
    /// count in full; from three times that they count for nothing. A long way crosses many of
    /// them and meets their mean, so from a height the far land lies in an even mist and the
    /// patches show on the land below.
    pub reach: f32,
}

/// How far a window is shut on average that is open under the height `low` of the small clouds
/// and shut from `high`, in a field of the spread 1: a window nobody looked through counts as
/// this much mist.
pub fn mean_shut((low, high): (f32, f32)) -> f32 {
    // A normal curve's heights, three spreads to either side.
    let (mut sum, mut weight) = (0.0, 0.0);
    for i in 0..=120 {
        let h = -3.0 + i as f32 * 0.05;
        let w = (-0.5 * h * h).exp();
        let t = ((h - low) / (high - low)).clamp(0.0, 1.0);
        sum += w * t * t * (3.0 - 2.0 * t);
        weight += w;
    }
    sum / weight
}

/// The yards of a way `run` long that count for a layer setting in over `soft` yards: next to
/// nothing of the first of them, and all but `soft` of a long one.
pub fn eased(run: f32, soft: f32) -> f32 {
    run * run / (run + soft).max(0.001)
}

/// How much of a layer lies under the height `y` over its base, in yards of its full thickness.
fn stack(y: f32, fade: f32) -> f32 {
    if y < 0.0 {
        y
    } else {
        fade * (1.0 - (-y / fade).exp())
    }
}

impl Air {
    /// What a clear spell leaves of the two near layers and of the two far ones for an eye at `x`
    /// and `z`, both 1 nearly all the time. The whole frame takes it alike: a spell is miles wide.
    /// It comes in fine weather, wherever there is mist and whether banks drift there or not, and
    /// never in rain or with the drift switched off. The far haze goes with it in part, or the
    /// evening's glow would stand alone over the opened land as a yellow band.
    pub fn thinned(&self, at: [f32; 2]) -> (f32, f32) {
        let spell = self.drift.clamp(0.0, 1.0) * self.fair.clamp(0.0, 1.0) * self.banks.clear(at);
        (1.0 - drift::CLEARS * spell, 1.0 - drift::CLEARS_FAR * spell)
    }

    /// The rows of `air.wesl`'s `Air` for an eye at `eye` (x, the height, z). What a pixel would
    /// work out alike for the whole frame is worked out here, and every exponent is one to the
    /// base 2, the chip's own.
    pub fn rows(&self, eye: [f32; 3]) -> [[f32; 4]; ROWS] {
        let l = &self.layers;
        let eye_y = eye[1];
        let height = |h: Height| {
            let y = eye_y - self.floor - h.base;
            [y, h.fade, stack(y, h.fade), -LOG2_E / h.fade]
        };
        let (from, to) = self.ends;
        let mut rows = [[0.0; 4]; ROWS];
        rows[0] = [1.0, from, to, self.sink];
        rows[1] = [self.toward[0], self.toward[1], self.toward[2], self.sky];
        rows[2] = height(l.high);
        rows[3] = height(l.low);
        let (near, far) = self.thinned([eye[0], eye[2]]);
        rows[4] = std::array::from_fn(|i| {
            let times = if i == GLOW || i == FAR {
                self.haze * far
            } else {
                self.density * near
            };
            -LOG2_E * l.of[i].density * times
        });
        rows[5] = l.of.map(|l| l.start);
        for (i, l) in l.of.iter().enumerate() {
            let (g, at) = (l.focus, 6 + 3 * i);
            // Screened over the shade, so no layer reaches white.
            let light = [0, 1, 2].map(|c| (1.0 - l.shade[c]) * l.sun[c]);
            rows[at] = [1.0 + g * g, 2.0 * g, l.scatter(), l.limit];
            rows[at + 1][..3].copy_from_slice(&l.shade);
            rows[at + 2][..3].copy_from_slice(&light);
        }
        rows[7 + 3 * FAR][3] = -LOG2_E / mix(FAR_FADE, FOOT_FADE, self.foot.clamp(0.0, 1.0));
        rows[7 + 3 * BROAD][3] = self.near.max(0.0);
        if self.drop > 0.0 {
            rows[8 + 3 * FAR][3] = -LOG2_E / self.drop;
        }
        let spread = l.banks.max(0.0) * self.drift.clamp(0.0, 1.0);
        rows[BANK_ROWS..CLOUDS_AT].copy_from_slice(&self.banks.rows([eye[0], eye[2]], spread));
        // The small clouds drift wherever there is mist, whether the hour has banks or not, as the
        // clear spells do; the drift's own switch stills them too. In a storm they are what the
        // wind can be seen by: fainter, and with no window in them.
        let foul = 1.0 - self.fair.clamp(0.0, 1.0);
        let small = self.puffs.spread.max(0.0)
            * self.drift.clamp(0.0, 1.0)
            * (1.0 - (1.0 - STORM_PUFFS) * foul);
        // Up to the full spread the field keeps its heights and every window and tone counts
        // that much less, so the clouds come and go with the weather without a jump; beyond it
        // the field itself is higher.
        let taller = if small > 0.0 { small.max(1.0) } else { 0.0 };
        let at = CLOUDS_AT + drift::CLOUD_ROWS;
        rows[CLOUDS_AT..at].copy_from_slice(&self.banks.cloud_rows(eye, taller));
        let mut p = self.puffs;
        p.tone *= 1.0 - (1.0 - STORM_TONE) * foul;
        p.near = p.near.max(STORM_SHUT.0 * foul);
        p.far = p.far.max(STORM_SHUT.1 * foul);
        rows[at] = [
            p.tone.max(0.0),
            self.veil.max(0.0),
            p.near.clamp(0.0, 1.0),
            p.far.clamp(0.0, 1.0),
        ];
        let far_open = (p.far_open.0, p.far_open.1.max(p.far_open.0 + 0.01));
        let open = (p.open.0, p.open.1.max(p.open.0 + 0.01));
        // The windows' means in the field as tall as it is drawn.
        let tall = taller.max(1.0);
        let shut = mean_shut((open.0 / tall, open.1 / tall));
        let far_shut = mean_shut((far_open.0 / tall, far_open.1 / tall));
        rows[at + 2] = [far_open.0, far_open.1, shut, far_shut];
        let (near_cell, far_cell) = drift::cloud_cells();
        rows[at + 3] = [near_cell, far_cell, p.reach.max(1.0), small.min(1.0)];
        let least = p.near.clamp(0.0, 1.0);
        let thick = if p.thick > 0.0 {
            p.thick.max(1.0)
        } else {
            (1.0 - least * (1.0 - shut)) / shut.max(0.05)
        };
        rows[at + 1] = [open.0, open.1, p.glow.clamp(0.0, 1.0), thick];
        rows
    }
}

/// What the mist leaves of a thing `way` (east, up, south) from the eye, 0 to 1: `rows` read as
/// `air.wesl`'s `layers` reads them, the banks and the small clouds at their mean. For what the
/// CPU dims by the mist, as a lamp's glow.
pub fn left(rows: &[[f32; 4]; ROWS], way: [f32; 3]) -> f32 {
    const LEAST_RISE: f32 = 0.25;
    let [state, _, high, low, exponent, start, of @ ..] = rows;
    if state[0] < 0.5 {
        return 1.0;
    }
    let limit = |i: usize| of[3 * i][3];
    let stacked =
        |lie: &[f32; 4], y: f32| y.min(0.0) + lie[1] * (1.0 - (y.max(0.0) * lie[3]).exp2());
    let sunk = |lie: &[f32; 4], rise: f32| (-(lie[0] + rise)).max(0.0) * state[3];
    let share = |lie: &[f32; 4], rise: f32, down: f32| {
        let under = if down > 0.0 {
            stacked(lie, lie[0] + down)
        } else {
            lie[2]
        };
        (stacked(lie, lie[0] + rise + down) - under) / rise
    };
    let len = (way[0] * way[0] + way[1] * way[1] + way[2] * way[2])
        .sqrt()
        .max(0.001);
    let rise = if way[1].abs() < LEAST_RISE {
        LEAST_RISE
    } else {
        way[1]
    };
    let down = sunk(high, rise);
    let tall = share(high, rise, down);
    let beyond = (len - start[FAR]).max(0.0);
    let middle = (high[0] + down + way[1] * (1.0 - 0.5 * beyond / len)).max(0.0);
    let over = (-way[1]).max(0.0) * of[3 * FAR + 2][3];
    let far = exponent[FAR] * beyond * (middle * of[3 * FAR + 1][3] + over).exp2();
    let glow = exponent[GLOW] * (len - start[GLOW]).max(0.0) * tall;
    let soft = of[3 * BROAD + 1][3];
    let broad = exponent[BROAD] * eased((len - start[BROAD]).max(0.0), soft) * tall;
    let (mut near, mut most) = (broad, limit(BROAD));
    if exponent[LOW] < 0.0 {
        let sheet = exponent[LOW]
            * eased((len - start[LOW]).max(0.0), soft)
            * share(low, rise, sunk(low, rise));
        near += sheet;
        most = mix(most, limit(LOW), sheet / near.min(-0.000_001));
    }
    [(limit(FAR), far), (limit(GLOW), glow), (most, near)]
        .into_iter()
        .map(|(limit, depth)| 1.0 - limit * (1.0 - depth.exp2()))
        .product()
}

/// A place on a map with its own mist through the day: a sphere of a player's table, as
/// `Light.dbc`'s are.
#[derive(Debug, Clone, PartialEq)]
struct Place {
    map: u32,
    /// Raw WoW x and y; `None` covers the whole map.
    at: Option<[f32; 2]>,
    /// Full within the first distance, gone at the second.
    reach: (f32, f32),
    /// By the minute of the day, ascending. None: the rule stands here.
    hours: Vec<(f32, Layers)>,
}

/// A player's own mist: places with their layers by the hour, read from a text file. The rule
/// stands where there is no place, and in a place that names no hour.
///
/// ```text
/// place 1 6430 480 800 1200        # map, x, y, full within, gone at; `place 1` alone the whole map
/// at 20:40 high 0 100 low 0 50     # the base and the fade of the two heights
/// broad 0.0019 0 0.7 393939 ff6545 2 0.6   # density, start, limit, shade, sun, strength, focus
/// glow 0.0001 200 1 272727 ff6545 2 0.9
/// drift 0.6                        # the banks' spread at this hour; without the line, the rule's
/// ```
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Table {
    places: Vec<Place>,
}

fn hex(s: &str) -> Option<[f32; 3]> {
    let v = u32::from_str_radix(s, 16).ok().filter(|_| s.len() == 6)?;
    Some([16, 8, 0].map(|sh| ((v >> sh) & 0xff) as f32 / 255.0))
}

impl Table {
    /// Reads a table; the error names the line.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut places: Vec<Place> = Vec::new();
        for (n, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or("");
            let words: Vec<&str> = line.split_whitespace().collect();
            let bad = || format!("line {}: {}", n + 1, line.trim());
            let numbers = |w: &[&str]| -> Result<Vec<f32>, String> {
                w.iter()
                    .map(|v| v.parse().ok().filter(|v: &f32| v.is_finite()))
                    .collect::<Option<_>>()
                    .ok_or_else(bad)
            };
            match words.as_slice() {
                [] => {}
                ["place", map, rest @ ..] => {
                    let map = map.parse().map_err(|_| bad())?;
                    let (at, reach) = match numbers(rest)?.as_slice() {
                        [] => (None, (0.0, 0.0)),
                        &[x, y, inner, outer] => (Some([x, y]), (inner, outer)),
                        _ => return Err(bad()),
                    };
                    places.push(Place {
                        map,
                        at,
                        reach,
                        hours: Vec::new(),
                    });
                }
                ["at", time, "high", hb, hf, "low", lb, lf] => {
                    let (h, m) = time.split_once(':').ok_or_else(bad)?;
                    let time = numbers(&[h, m])?;
                    let h = numbers(&[hb, hf, lb, lf])?;
                    let layers = Layers {
                        high: Height {
                            base: h[0],
                            fade: h[1].max(1.0),
                        },
                        low: Height {
                            base: h[2],
                            fade: h[3].max(1.0),
                        },
                        of: Default::default(),
                        banks: RULE_S_BANKS,
                    };
                    let place = places.last_mut().ok_or_else(bad)?;
                    place.hours.push((time[0] * 60.0 + time[1], layers));
                }
                ["drift", spread] => {
                    let spread = numbers(&[spread])?[0].clamp(0.0, 1.0);
                    let hour = places.last_mut().and_then(|p| p.hours.last_mut());
                    hour.ok_or_else(bad)?.1.banks = spread;
                }
                [name, density, start, limit, shade, sun, strength, focus] => {
                    let i = ["broad", "glow", "far", "low"]
                        .iter()
                        .position(|n| n == name)
                        .ok_or_else(bad)?;
                    let v = numbers(&[density, start, limit, strength, focus])?;
                    let layer = Layer {
                        density: v[0].max(0.0),
                        start: v[1].max(0.0),
                        limit: v[2].clamp(0.0, 1.0),
                        shade: hex(shade).ok_or_else(bad)?,
                        sun: hex(sun).ok_or_else(bad)?,
                        strength: v[3].max(0.0),
                        focus: v[4].clamp(0.0, 0.95),
                    };
                    let hour = places.last_mut().and_then(|p| p.hours.last_mut());
                    hour.ok_or_else(bad)?.1.of[i] = layer;
                }
                _ => return Err(bad()),
            }
        }
        for p in &mut places {
            p.hours.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        Ok(Self { places })
    }

    /// The mist over a raw WoW position at a minute of the day, laid over the `rule`'s. Places apply
    /// from the farthest to the nearest, each by how deep the position lies in it.
    pub fn over(&self, rule: &Layers, map: u32, at: [f32; 2], minute: f32) -> Layers {
        let mut here: Vec<(f32, &Place)> = self
            .places
            .iter()
            .filter(|p| p.map == map)
            .map(|p| {
                let d =
                    p.at.map_or(f32::MAX, |c| (c[0] - at[0]).hypot(c[1] - at[1]));
                (d, p)
            })
            .filter(|(d, p)| p.at.is_none() || *d < p.reach.1)
            .collect();
        here.sort_by(|a, b| b.0.total_cmp(&a.0));
        here.into_iter().fold(*rule, |under, (d, p)| {
            let layers = by_hour(&p.hours, minute, rule).unwrap_or(*rule);
            let weight = match p.at {
                None => 1.0,
                Some(_) => ((p.reach.1 - d) / (p.reach.1 - p.reach.0).max(1.0)).clamp(0.0, 1.0),
            };
            under.lerp(&layers, weight)
        })
    }
}

/// The value at a minute between the two hours round it, across midnight too, with the `rule`'s
/// banks at an hour that names none.
fn by_hour(hours: &[(f32, Layers)], minute: f32, rule: &Layers) -> Option<Layers> {
    const DAY: f32 = 1440.0;
    if hours.is_empty() {
        return None;
    }
    let next = hours.iter().position(|(t, _)| *t > minute).unwrap_or(0);
    let prev = (next + hours.len() - 1) % hours.len();
    let ((t0, a), (t1, b)) = (&hours[prev], &hours[next]);
    let (a, b) = (a.with_banks_of(rule), b.with_banks_of(rule));
    let span = (t1 - t0).rem_euclid(DAY);
    if span == 0.0 {
        return Some(a);
    }
    Some(a.lerp(&b, (minute - t0).rem_euclid(DAY) / span))
}

/// The valley floor round an eye, from heights sampled there with their weights: the height a
/// sixth of the ground lies under. Not the lowest, which a gorge or a shaft would set alone.
pub fn floor(samples: &mut [(f32, f32)]) -> Option<f32> {
    const SHARE: f32 = 1.0 / 6.0;
    samples.sort_by(|a, b| a.0.total_cmp(&b.0));
    let whole: f32 = samples.iter().map(|s| s.1).sum();
    let mut under = 0.0;
    samples.iter().find_map(|&(height, weight)| {
        under += weight;
        (weight > 0.0 && under >= whole * SHARE).then_some(height)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVENING: Zone = Zone {
        fog: [0.45, 0.34, 0.35],
        sunlight: [1.0, 0.5, 0.0],
        sun_height: 0.1,
        storm: 0.0,
        thick: 1.0,
        tall: 1.0,
        low: 0.0,
    };

    /// Haze at a far mountain's foot: none at a share of 0; at 1 a cliff two miles off is hidden
    /// at its foot, clearer at its top, and what stands near is as clear as it was.
    #[test]
    fn a_far_cliff_stands_in_haze_from_its_foot_up() {
        let mut far = Layer {
            density: 0.0006,
            start: 3000.0,
            limit: 1.0,
            shade: [0.87, 0.67, 0.55],
            ..Layer::default()
        };
        let layers = |far: Layer| Layers {
            high: Height {
                base: 0.0,
                fade: 100.0,
            },
            low: Height {
                base: 0.0,
                fade: 50.0,
            },
            of: [Layer::default(), Layer::default(), far, Layer::default()],
            banks: 0.0,
        };
        assert_eq!(layers(far).footed(0.0, 1.0), layers(far));
        let footed = layers(far).footed(1.0, 1.0).of[FAR];
        let hidden = |yards: f32, high: f32| {
            let depth = footed.density * (yards - footed.start).max(0.0);
            1.0 - (-depth * (-0.5 * high / FOOT_FADE).exp()).exp()
        };
        assert!(hidden(3500.0, 0.0) > 0.95);
        assert!(hidden(3500.0, 1200.0) < 0.8);
        assert_eq!(hidden(800.0, 0.0), 0.0);
        let red = |c: [f32; 3]| c[0] - c[2];
        assert!(red(footed.shade) < 0.6 * red(far.shade));
        // By night and at dusk the colour is the sky's, met before.
        assert_eq!(layers(far).footed(1.0, 0.0).of[FAR].shade, far.shade);
        // A layer that begins nearer keeps its place.
        far.start = 200.0;
        assert_eq!(layers(far).footed(1.0, 1.0).of[FAR].start, 200.0);
    }

    fn air(zone: Zone) -> Air {
        Air {
            layers: zone.layers(),
            floor: 40.0,
            density: 1.0,
            haze: 1.0,
            sink: 0.0,
            drop: 0.0,
            foot: 0.0,
            near: 0.0,
            // A moment between two clear spells.
            banks: (3..)
                .map(|i| Banks::at(f64::from(i) * 300.0, 0.0))
                .find(|banks| banks.clear(EYE) == 0.0)
                .unwrap(),
            drift: 0.0,
            puffs: Puffs::default(),
            fair: 1.0,
            toward: [0.6, 0.2, 0.774_596_7],
            veil: 0.0,
            sky: 8000.0,
            ends: (1277.0, 8000.0),
        }
    }

    /// Where the tests' eye stands on the map.
    const EYE: [f32; 2] = [6420.0, 480.0];

    /// A colour already weighted, and the share of the surface behind it that stays.
    type Veil = ([f32; 3], f32);
    const NOTHING: Veil = ([0.0; 3], 1.0);

    fn along(a: [f32; 3], b: [f32; 3]) -> f32 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    const LEAST_RISE: f32 = 0.25;

    /// `air.wesl`'s `banked`, line for line: how thick the banks are along `way` for the broad
    /// layer and for the low sheet.
    fn banked(rows: &[[f32; 4]; ROWS], way: [f32; 3]) -> [f32; 2] {
        let [state, _, high, low, exponent, start, ..] = rows;
        let waves: &[[f32; 4]; drift::WAVES] = rows[BANK_ROWS..CLOUDS_AT].try_into().unwrap();
        if waves[3][0] == 0.0 {
            return [1.0; 2];
        }
        let banks = |part: (f32, f32)| drift::mean(waves, [way[0], way[2]], part.0, part.1);
        let within = |lie: &[f32; 4], y: f32, rise: f32, start: f32| {
            let cross = ((2.0 * lie[1] - y) / rise).clamp(start, 1.0);
            (
                if rise < 0.0 { cross } else { start },
                if rise > 0.0 { cross } else { 1.0 },
            )
        };
        let sunk = |lie: &[f32; 4], rise: f32| (-(lie[0] + rise)).max(0.0) * state[3];
        let len = along(way, way).sqrt().max(0.001);
        let rise = if way[1].abs() < LEAST_RISE {
            LEAST_RISE
        } else {
            way[1]
        };
        let part = |lie: &[f32; 4], start: f32| {
            within(lie, lie[0] + sunk(lie, rise), rise, (start / len).min(1.0))
        };
        let broad = banks(part(high, start[0]));
        if exponent[3] >= 0.0 {
            return [broad; 2];
        }
        [broad, banks(part(low, start[3]))]
    }

    /// `air.wesl`'s `layers`, line for line, from the rows it reads; `bank` is [`banked`] of the
    /// way, or of the corners of the surface it ends on.
    fn drawn(rows: &[[f32; 4]; ROWS], way: [f32; 3], behind: Veil, bank: [f32; 2]) -> Veil {
        let [state, toward, high, low, exponent, start, of @ ..] = rows;
        let stacked =
            |lie: &[f32; 4], y: f32| y.min(0.0) + lie[1] * (1.0 - (y.max(0.0) * lie[3]).exp2());
        let sunk = |lie: &[f32; 4], rise: f32| (-(lie[0] + rise)).max(0.0) * state[3];
        let mean_share = |lie: &[f32; 4], rise: f32, down: f32| {
            let under = if down > 0.0 {
                stacked(lie, lie[0] + down)
            } else {
                lie[2]
            };
            (stacked(lie, lie[0] + rise + down) - under) / rise
        };
        let len = along(way, way).sqrt().max(0.001);
        let lit = along(way, [toward[0], toward[1], toward[2]]) / len;
        let colour = |i: usize| {
            let (scatter, shade, light) = (of[3 * i], of[3 * i + 1], of[3 * i + 2]);
            let d = scatter[0] - scatter[1] * lit;
            let caught = scatter[2] / (scatter[2] + d * d.sqrt());
            [0, 1, 2].map(|c| shade[c] + light[c] * caught)
        };
        let limit = |i: usize| of[3 * i][3];
        let veil = |out: Veil, rgb: [f32; 3], hidden: f32| {
            (mix3(out.0, rgb, hidden), out.1 * (1.0 - hidden))
        };
        let rise = if way[1].abs() < LEAST_RISE {
            LEAST_RISE
        } else {
            way[1]
        };
        let down = sunk(high, rise);
        let share = mean_share(high, rise, down);
        let mut out = behind;
        if len > start[1].min(start[2]) {
            let beyond = (len - start[2]).max(0.0);
            let middle = (high[0] + down + way[1] * (1.0 - 0.5 * beyond / len)).max(0.0);
            let over = (-way[1]).max(0.0) * of[3 * FAR + 2][3];
            let far = exponent[2] * beyond * (middle * of[3 * FAR + 1][3] + over).exp2();
            let glow = exponent[1] * (len - start[1]).max(0.0) * share;
            out = veil(out, colour(FAR), limit(FAR) * (1.0 - far.exp2()));
            out = veil(out, colour(GLOW), limit(GLOW) * (1.0 - glow.exp2()));
        }
        let soft = of[3 * BROAD + 1][3];
        let mut depth = exponent[0] * eased((len - start[0]).max(0.0), soft) * share * bank[0];
        let mut near = colour(BROAD);
        let mut most = limit(BROAD);
        if exponent[3] < 0.0 {
            let low_down = sunk(low, rise);
            let sheet = exponent[3]
                * eased((len - start[3]).max(0.0), soft)
                * mean_share(low, rise, low_down)
                * bank[1];
            depth += sheet;
            let part = sheet / depth.min(-0.000_001);
            near = mix3(near, colour(LOW), part);
            most = mix(most, limit(LOW), part);
        }
        veil(out, near, most * (1.0 - depth.exp2()))
    }

    impl Air {
        /// What the mist makes of a surface `way` (east, up, south) from an eye at `eye_y`.
        fn through(&self, eye_y: f32, way: [f32; 3], behind: Veil) -> Veil {
            let rows = self.rows([EYE[0], eye_y, EYE[1]]);
            drawn(&rows, way, behind, banked(&rows, way))
        }

        /// The same from the layers themselves, their thickness added up over small steps.
        fn stepped(&self, eye_y: f32, way: [f32; 3], behind: Veil) -> Veil {
            const STEPS: usize = 4000;
            let l = &self.layers;
            let len = along(way, way).sqrt();
            let lit = along(way, self.toward) / len;
            let waves = self
                .banks
                .rows(EYE, l.banks.max(0.0) * self.drift.clamp(0.0, 1.0));
            // How thick the banks are at the share `t` of the way.
            let bank = |i: usize, t: f32| {
                if i == GLOW || i == FAR {
                    return 1.0;
                }
                drift::field(&waves, [way[0] * t, way[2] * t]).max(0.0)
            };
            let depth = |i: usize, h: Height| {
                let step = len / STEPS as f32;
                // The base sinks to a surface that lies under it.
                let down = (-(eye_y + way[1] - self.floor - h.base)).max(0.0) * self.sink;
                // A near layer sets in over `near` yards: a step counts by how fast [`eased`] grows
                // at its place on the way.
                let sets_in = |t: f32| {
                    let (run, soft) = (t * len - l.of[i].start, self.near);
                    if i == GLOW || i == FAR || soft <= 0.0 {
                        1.0
                    } else {
                        run * (run + 2.0 * soft) / ((run + soft) * (run + soft))
                    }
                };
                let full: f64 = (0..STEPS)
                    .map(|n| (n as f32 + 0.5) / STEPS as f32)
                    .filter(|t| t * len > l.of[i].start)
                    .map(|t| {
                        let y = eye_y + way[1] * t - self.floor - h.base + down;
                        (y, bank(i, t) * sets_in(t))
                    })
                    .map(|(y, bank)| f64::from((-y.max(0.0) / h.fade).exp() * step * bank))
                    .sum();
                let (near, far) = self.thinned(EYE);
                let times = if i == GLOW || i == FAR {
                    self.haze * far
                } else {
                    self.density * near
                };
                // The far layer thins the higher the eye stands over what it looks at.
                let seen_from_above = if i == FAR && self.drop > 0.0 {
                    (-(-way[1]).max(0.0) / self.drop).exp()
                } else {
                    1.0
                };
                l.of[i].density * times * seen_from_above * full as f32
            };
            let colour = |l: &Layer| {
                let g = l.focus;
                let a = l.scatter() * (1.0 + g * g - 2.0 * g * lit).powf(-1.5);
                [0, 1, 2].map(|c| l.shade[c] + (1.0 - l.shade[c]) * l.sun[c] * a / (1.0 + a))
            };
            let mut out = behind;
            let mut veil = |rgb: [f32; 3], limit: f32, depth: f32| {
                let hidden = limit * (1.0 - (-depth).exp());
                out = (mix3(out.0, rgb, hidden), out.1 * (1.0 - hidden));
            };
            let tall = Height {
                fade: FAR_FADE,
                ..l.high
            };
            for (i, h) in [(FAR, tall), (GLOW, l.high)] {
                veil(colour(&l.of[i]), l.of[i].limit, depth(i, h));
            }
            // The two near layers lie in one another, so they count by their depths.
            let (broad, low) = (&l.of[BROAD], &l.of[LOW]);
            let (b, w) = (depth(BROAD, l.high), depth(LOW, l.low));
            let part = w / (b + w).max(1e-6);
            let near = mix3(colour(broad), colour(low), part);
            veil(near, mix(broad.limit, low.limit, part), b + w);
            out
        }
    }

    #[test]
    fn at_a_low_sun_the_far_haze_takes_the_skys_ring() {
        assert_eq!((dusk(0.99), dusk(-0.17)), (0.0, 0.0));
        assert!(dusk(0.05) > 0.99);
        let ring = [0.9, 0.6, 0.4];
        let plain = EVENING.layers();
        let met = plain.meet_dusk(ring, 1.0);
        assert_eq!(met.of[2].shade, ring);
        assert_eq!(met.of[1].sun, ring);
        assert_eq!(plain.meet_dusk(ring, 0.0), plain);
        assert_eq!(veil(0.0, VEIL_NIGHT, 0.0), VEIL_DAY);
        assert!((veil(1.0, VEIL_NIGHT, 0.0) - VEIL_NIGHT).abs() < 1e-6);
    }

    #[test]
    fn a_moon_that_has_set_lights_no_mist() {
        assert_eq!(moon_up(-0.125), 0.0);
        assert_eq!(moon_up(0.0), 0.0);
        assert!(moon_up(0.04) > 0.0 && moon_up(0.04) < 1.0);
        assert_eq!(moon_up(0.8), 1.0);
    }

    /// What the shader draws against thousands of small steps through the layers, from eyes under,
    /// in and over the mist, over ways that climb, sink and lie level: no more than four of 255
    /// steps of a colour apart, before a black surface and a white one. The most there is comes from
    /// the far layer, whose thickness is taken at the middle of its way.
    #[test]
    fn the_shader_draws_the_sum_of_small_steps() {
        let wood = Zone {
            thick: 2.0,
            tall: 4.0,
            low: 1.0,
            ..EVENING
        };
        let mut late = air(wood);
        for layer in &mut late.layers.of {
            layer.start += 60.0;
        }
        // The same with the base sinking to what one looks down on, the far layer thinning from
        // above, and a setting that thickens the near layers alone.
        let sinking = Air {
            sink: 1.0,
            ..air(wood)
        };
        let from_above = Air {
            sink: 1.0,
            drop: 300.0,
            density: 2.0,
            ..air(EVENING)
        };
        // The same with near layers that set in over ninety yards.
        let setting_in = Air {
            sink: 1.0,
            near: 90.0,
            density: 2.0,
            ..air(wood)
        };
        let mut worst = 0.0f32;
        for air in [
            air(EVENING),
            air(wood),
            late,
            sinking,
            from_above,
            setting_in,
        ] {
            for eye in [10.0f32, 42.0, 120.0, 700.0] {
                for (flat, rise) in [
                    (3.0f32, -1.7f32),
                    (40.0, 0.0),
                    (90.0, 0.2),
                    (90.0, 0.3),
                    (400.0, 90.0),
                    (900.0, -60.0),
                    (1100.0, 300.0),
                    (3000.0, 900.0),
                    (7000.0, -200.0),
                    (7000.0, 1200.0),
                ] {
                    for turn in [[0.6, 0.8], [-0.6, -0.8], [0.8, -0.6]] {
                        let way = [flat * turn[0], rise, flat * turn[1]];
                        let got = air.through(eye, way, NOTHING);
                        let want = air.stepped(eye, way, NOTHING);
                        // And what the CPU takes for the share left is the shader's.
                        let kept = left(&air.rows([EYE[0], eye, EYE[1]]), way);
                        assert!((kept - got.1).abs() < 1e-4, "{way:?}: {kept} {got:?}");
                        for c in 0..3 {
                            let black = (got.0[c] - want.0[c]).abs();
                            let white = (got.0[c] + got.1 - want.0[c] - want.1).abs();
                            worst = worst.max(black).max(white);
                            assert!(
                                black.max(white) < 4.0 / 255.0,
                                "eye {eye} way {way:?}: {got:?} against {want:?}"
                            );
                        }
                    }
                }
            }
        }
        assert!(worst > 0.0, "nothing was compared");
        assert_eq!(left(&[[0.0; 4]; ROWS], [500.0, 0.0, 0.0]), 1.0, "no mist");
    }

    /// A way as good as level is no special case one could see: from just under the least rise to
    /// just over it nothing jumps, and an eye deep under the mist's floor reads the same.
    #[test]
    fn a_level_way_shows_no_step() {
        let air = air(EVENING);
        for eye in [-400.0f32, 39.0, 60.0, 300.0] {
            let seen = |rise: f32| air.through(eye, [700.0, rise, 0.0], NOTHING);
            for (a, b) in [(-0.26, -0.24), (0.0, 0.1), (0.24, 0.26)] {
                let (a, b) = (seen(a), seen(b));
                assert!((a.1 - b.1).abs() < 0.5 / 255.0, "{eye}: {a:?} {b:?}");
            }
        }
    }

    /// The point of the whole thing: at the same distance the foot of a mountain is hidden far more
    /// than its peak, and an eye above the mist still sees it lie in the valley.
    #[test]
    fn feet_sink_and_peaks_stand_clear() {
        let air = air(EVENING);
        let seen = |eye: f32, rise: f32| air.through(eye, [2000.0, rise, 0.0], NOTHING).1;
        assert!(seen(60.0, 0.0) < 0.3, "{}", seen(60.0, 0.0));
        assert!(seen(60.0, 600.0) > 0.45, "{}", seen(60.0, 600.0));
        let above = air.through(500.0, [300.0, 0.0, 0.0], NOTHING).1;
        assert!(above > 0.98, "{above}");
        assert!(seen(500.0, -460.0) < 0.75);
    }

    /// Between tall trees it climbs the slope behind them and is no thicker at their feet.
    #[test]
    fn mist_between_tall_trees_stands_higher() {
        let wood = air(Zone {
            tall: 4.0,
            ..EVENING
        });
        let seen = |air: &Air, rise: f32| air.through(5.0, [600.0, rise, 0.0], NOTHING).1;
        let open = air(EVENING);
        assert!(seen(&wood, 300.0) < seen(&open, 300.0) - 0.1);
        assert!((seen(&wood, 0.0) - seen(&open, 0.0)).abs() < 0.05);
    }

    /// Warm towards the sun, the zone's own colour away from it, and never white.
    #[test]
    fn the_sun_colours_the_mist_and_never_burns_it_out() {
        for sun_height in [-0.17f32, -0.05, 0.05, 0.3, 0.9, 1.0] {
            for sunlight in [[1.0, 0.53, 0.0], [1.0, 1.0, 1.0]] {
                let mut air = air(Zone {
                    sun_height,
                    sunlight,
                    ..EVENING
                });
                air.toward = [1.0, 0.0, 0.0];
                let (rgb, _) = air.through(60.0, [8000.0, 0.0, 0.0], NOTHING);
                assert!(rgb.iter().all(|c| *c < 0.93), "{rgb:?}");
            }
        }
        let air = air(EVENING);
        let look = |sign: f32| {
            let way = air.toward.map(|v| v * sign * 1500.0);
            let (rgb, left) = air.through(60.0, way, NOTHING);
            rgb.map(|c| c / (1.0 - left))
        };
        let (to, from) = (look(1.0), look(-1.0));
        assert!(to[0] - to[2] > from[0] - from[2] + 0.05, "{to:?} {from:?}");
        assert!(
            (from[0] - air.layers.of[BROAD].shade[0]).abs() < 0.05,
            "{from:?}"
        );
    }

    /// What lies behind counts through the mist, and with none of it nothing changes.
    #[test]
    fn thin_air_changes_nothing() {
        let mut air = air(EVENING);
        (air.density, air.haze) = (0.0, 0.0);
        let behind = ([0.2, 0.1, 0.05], 0.5);
        assert_eq!(air.through(60.0, [900.0, 5.0, 40.0], behind), behind);
    }

    #[test]
    fn a_zone_s_mist_lies_low_only_where_it_has_a_sheet() {
        assert_eq!(EVENING.layers().of[LOW].density, 0.0);
        let sheet = Zone {
            low: 1.0,
            ..EVENING
        };
        let l = sheet.layers();
        assert!(l.of[LOW].density > 0.0 && l.low.fade < l.high.fade);
        let storm = Zone {
            storm: 1.0,
            ..EVENING
        };
        assert!(storm.layers().of[BROAD].density > 2.0 * EVENING.layers().of[BROAD].density);
        assert_eq!(storm.layers().of[GLOW].strength, 0.0);
    }

    /// The glow brings a wide patch of mist to the colour meant for it, and no glow changes none.
    #[test]
    fn the_glow_ends_at_the_colour_meant() {
        let meant = EVENING.layers();
        assert_eq!(meant.under_glow(0.0), meant);
        for weight in [0.3f32, 0.65, 1.0] {
            let drawn = meant.under_glow(weight);
            for (m, d) in meant.of.iter().zip(&drawn.of) {
                for (want, c) in m.shade.iter().zip(d.shade) {
                    assert!((c + weight * c * c - want).abs() < 1e-5, "{want} {c}");
                }
                assert_eq!((m.sun, m.density), (d.sun, d.density));
            }
        }
    }

    #[test]
    fn the_rows_carry_the_setting_and_where_the_world_ends() {
        let mut air = air(EVENING);
        let once = air.rows([0.0, 130.0, 0.0]);
        air.density = 1.5;
        let more = air.rows([0.0, 130.0, 0.0]);
        assert_eq!(more[0], [1.0, 1277.0, 8000.0, 0.0]);
        assert_eq!((more[1][3], more[2][0]), (8000.0, 90.0));
        assert!((more[4][BROAD] - 1.5 * once[4][BROAD]).abs() < 1e-9);
        assert_eq!(more[7][..3], EVENING.layers().of[BROAD].shade);
        // A wall no farther than the eye divides by nothing.
        air.ends = (0.0, 0.0);
        assert!(air.rows([0.0, 130.0, 0.0])[0].iter().all(|v| v.is_finite()));
    }

    /// The banks thicken and thin the two near layers and leave the far ones alone: over a way
    /// of a few hundred yards the mist is now thin, now thick, by where the banks are, and over
    /// the whole land it is the still mist's again. With the dial at 0, or in a zone without
    /// banks, the rows are the still mist's to the last digit.
    #[test]
    fn banks_drift_through_the_near_layers_alone() {
        let mut still = air(EVENING);
        let mut drifting = Air {
            drift: 1.0,
            ..still
        };
        assert!(drifting.layers.banks > 0.3);
        let eye = [EYE[0], 45.0, EYE[1]];
        assert_ne!(still.rows(eye), drifting.rows(eye));
        assert_eq!(
            still.rows(eye)[..BANK_ROWS],
            drifting.rows(eye)[..BANK_ROWS]
        );
        drifting.layers.banks = 0.0;
        still.layers.banks = 0.0;
        assert_eq!(still.rows(eye), drifting.rows(eye));
        drifting.layers.banks = 0.5;
        // Near: the share of a surface left 400 yd away, all round and over an hour.
        let (mut least, mut most, mut sum, mut n) = (1.0f32, 0.0f32, 0.0f32, 0);
        for secs in 0..40 {
            drifting.banks = Banks::at(f64::from(secs) * 97.0, 0.0);
            // A clear spell is another test's.
            if drifting.banks.clear(EYE) > 0.0 {
                continue;
            }
            for turn in 0..12 {
                let (sin, cos) = (turn as f32 * std::f32::consts::FRAC_PI_6).sin_cos();
                let left = drifting
                    .through(45.0, [400.0 * cos, 0.0, 400.0 * sin], NOTHING)
                    .1;
                (least, most) = (least.min(left), most.max(left));
                sum += left;
                n += 1;
            }
        }
        let even = air(EVENING).through(45.0, [400.0, 0.0, 0.0], NOTHING).1;
        assert!(
            least < even - 0.1 && most > even + 0.1,
            "{least} {even} {most}"
        );
        assert!(
            (sum / n as f32 - even).abs() < 0.03,
            "{} {even}",
            sum / n as f32
        );
        // Far: the far layer alone is left out there, and it stands still.
        let far = |air: &Air| air.through(2000.0, [6000.0, 1500.0, 0.0], NOTHING);
        let (a, b) = (far(&drifting), far(&air(EVENING)));
        assert!((a.1 - b.1).abs() < 0.01, "{a:?} {b:?}");
    }

    /// A clear spell takes most of the two near layers away for the whole view and two thirds of
    /// the far ones; it comes with or without banks, half of it in weather half fine, and neither in
    /// rain nor with the dial at 0.
    #[test]
    fn a_clear_spell_thins_the_near_mist_where_banks_drift() {
        let eye = [EYE[0], 45.0, EYE[1]];
        let moment = |wanted: fn(f32) -> bool| {
            (0..4000)
                .map(|i| Banks::at(f64::from(i) * 30.0, 0.0))
                .find(|b| wanted(b.clear(EYE)))
                .unwrap()
        };
        let mut air = Air {
            drift: 1.0,
            ..air(EVENING)
        };
        air.banks = moment(|clear| clear == 0.0);
        let usual = air.rows(eye);
        air.banks = moment(|clear| clear > 0.95);
        let clear = air.rows(eye);
        for near in [BROAD, LOW] {
            assert!(usual[4][near] <= 0.0);
            assert!(clear[4][near].abs() <= 0.2 * usual[4][near].abs());
        }
        for far in [GLOW, FAR] {
            let left = clear[4][far] / usual[4][far];
            assert!((0.3..0.45).contains(&left), "{left}");
        }
        air.layers.banks = 0.0;
        assert_eq!(air.rows(eye)[4], clear[4]);
        air.fair = 0.5;
        let half = air.rows(eye)[4][BROAD] / usual[4][BROAD];
        assert!((0.55..0.62).contains(&half), "{half}");
        air.fair = 0.0;
        assert_eq!(air.rows(eye)[4], usual[4]);
        air.fair = 1.0;
        air.drift = 0.0;
        assert_eq!(air.rows(eye)[4], usual[4]);
    }

    /// Fine weather has the banks and the clear spells in full, and by four tenths of a storm
    /// the mist lies even.
    #[test]
    fn rain_lays_the_mist_evenly() {
        assert_eq!((calm(0.0), calm(0.4), calm(1.0)), (1.0, 0.0, 0.0));
        assert!((0.3..0.7).contains(&calm(0.2)));
    }

    /// With banks the shader's sum is no longer exact: it takes each layer's own depth times the
    /// banks' mean on the part of the way that lies in the layer, where small steps weigh every
    /// yard by how thick the layer is there. The two stay close: a twentieth of a surface on
    /// most ways, never a quarter.
    #[test]
    fn with_banks_the_shader_stays_near_the_sum_of_small_steps() {
        let wood = Zone {
            thick: 2.0,
            tall: 4.0,
            low: 1.0,
            ..EVENING
        };
        let (mut worst, mut sum, mut n) = (0.0f32, 0.0f32, 0);
        for zone in [EVENING, wood] {
            let air = Air {
                drift: 1.0,
                sink: 1.0,
                ..air(zone)
            };
            for eye in [10.0f32, 42.0, 120.0, 700.0] {
                for (flat, rise) in [
                    (40.0f32, 0.0f32),
                    (150.0, 4.0),
                    (400.0, 90.0),
                    (400.0, -30.0),
                    (900.0, -60.0),
                    (1100.0, 300.0),
                    (3000.0, -600.0),
                    (7000.0, 1200.0),
                ] {
                    for turn in 0..9 {
                        let (sin, cos) = (turn as f32 * 0.7).sin_cos();
                        let way = [flat * cos, rise, flat * sin];
                        let got = air.through(eye, way, NOTHING);
                        let want = air.stepped(eye, way, NOTHING);
                        let off = (got.1 - want.1).abs();
                        worst = worst.max(off);
                        sum += off;
                        n += 1;
                    }
                }
            }
        }
        assert!(sum / (n as f32) < 0.05, "{}", sum / n as f32);
        // The worst single way depends on where the banks stand at the test's moment.
        assert!(worst < 0.3, "{worst}");
    }

    const TWO: &str = "\
        place 1  # the whole map\n\
        at 6:00 high 0 90 low 0 40\n\
        broad 0.001 0 0.6 404040 ffffff 1 0.5\n\
        at 18:00 high 0 90 low 0 40\n\
        broad 0.001 0 1.0 808080 ffffff 1 0.5\n\
        \n\
        place 1 6000 500 800 1200\n\
        at 0:00 high 10 100 low 0 50\n\
        broad 0.002 0 0.7 000000 ff8000 2 0.6\n\
        low 0.001 0 0.5 202020 ffffff 1 0.4\n\
        \n\
        place 1 -6000 0 100 200  # the rule stands here\n";

    #[test]
    fn a_table_blends_by_the_hour_and_by_the_place() {
        let t = Table::parse(TWO).unwrap();
        let rule = EVENING.layers();
        assert_eq!(t.over(&rule, 0, [0.0, 0.0], 600.0), rule, "another map");
        assert_eq!(t.over(&rule, 1, [-6000.0, 50.0], 600.0), rule);
        let at = |at: [f32; 2], minute: f32| t.over(&rule, 1, at, minute);
        let noon = at([0.0, 0.0], 720.0).of[BROAD];
        assert!((noon.density - 0.001).abs() < 1e-6 && (noon.limit - 0.8).abs() < 1e-6);
        // Midnight lies half way from the evening to the morning.
        let night = at([0.0, 0.0], 0.0).of[BROAD];
        assert!((night.limit - 0.8).abs() < 1e-6);
        let inside = at([6100.0, 500.0], 720.0);
        assert_eq!(inside.high.base, 10.0);
        assert_eq!(inside.of[BROAD].sun, [1.0, 128.0 / 255.0, 0.0]);
        let edge = at([7000.0, 500.0], 720.0);
        assert!((edge.high.base - 5.0).abs() < 1e-3);
        assert!((edge.of[BROAD].density - 0.0015).abs() < 1e-6);
    }

    /// Half way into a place whose sheet nothing outside has, half the sheet lies there, in its own
    /// colour and not in half of it.
    #[test]
    fn a_layer_fades_in_with_its_own_look() {
        let t = Table::parse(TWO).unwrap();
        let sheet = Layers {
            of: Default::default(),
            ..EVENING.layers()
        };
        let edge = t.over(&sheet, 1, [7000.0, 500.0], 720.0).of[LOW];
        assert!((edge.density - 0.0005).abs() < 1e-6);
        assert_eq!((edge.limit, edge.shade), (0.5, [32.0 / 255.0; 3]));
    }

    /// An hour's `drift` line sets the banks' spread there; an hour without one keeps the rule's.
    #[test]
    fn a_table_s_hour_names_its_banks_or_keeps_the_rule_s() {
        let text = "place 1\nat 6:00 high 0 90 low 0 40\ndrift 0.2\nat 18:00 high 0 90 low 0 40\n";
        let t = Table::parse(text).unwrap();
        let rule = EVENING.layers();
        assert!((rule.banks - 0.6).abs() < 1e-6);
        let at = |minute: f32| t.over(&rule, 1, [0.0, 0.0], minute).banks;
        assert!((at(360.0) - 0.2).abs() < 1e-6);
        assert!((at(1080.0) - 0.6).abs() < 1e-6);
        assert!((at(720.0) - 0.4).abs() < 1e-6);
        assert!(
            Table::parse("place 1\ndrift 0.2").is_err(),
            "no hour to set it for"
        );
    }

    #[test]
    fn a_broken_table_names_its_line() {
        for (text, line) in [
            ("place 1 2 3", "line 1"),
            ("at 6:00 high 0 90 low 0 40", "line 1"),
            ("place 0\nat 6 high 0 90 low 0 40", "line 2"),
            (
                "place 0\nat 6:00 high 0 90 low 0 40\nbroad 1 0 1 12 ffffff 1 0",
                "line 3",
            ),
            ("place 0\nmist 1 0 1 121212 ffffff 1 0", "line 2"),
        ] {
            let e = Table::parse(text).unwrap_err();
            assert!(e.starts_with(line), "{text:?}: {e}");
        }
    }

    #[test]
    fn the_floor_is_the_valley_not_its_deepest_hole() {
        let mut ground: Vec<(f32, f32)> = (0..100).map(|i| (50.0 + i as f32, 1.0)).collect();
        ground.push((-400.0, 1.0));
        ground.push((-900.0, 0.0));
        let f = floor(&mut ground).unwrap();
        assert!((60.0..70.0).contains(&f), "{f}");
        assert_eq!(floor(&mut []), None);
        assert_eq!(floor(&mut [(7.0, 0.0)]), None);
    }

    /// The small clouds drift wherever there is mist, with banks in the hour or without: fine
    /// weather has them in full, a storm drives fainter ones with no window in them, and the
    /// drift's own dial stills them. Without them the rows are the mist's without clouds to the
    /// last digit.
    #[test]
    fn small_clouds_need_the_drift_but_no_banks_and_a_storm_shuts_their_windows() {
        let eye = [EYE[0], 45.0, EYE[1]];
        let height = |air: &Air| air.rows(eye)[CLOUDS_AT + 1][2];
        let amount = |air: &Air| air.rows(eye)[MIRROR_ROW - 1][3];
        let puffs = Puffs {
            spread: 1.0,
            tone: 0.2,
            near: 0.1,
            far: 0.5,
            open: (-1.0, -0.2),
            far_open: (-1.3, 0.5),
            glow: 0.4,
            thick: 0.0,
            reach: 1200.0,
        };
        let mut clouded = Air {
            drift: 1.0,
            puffs,
            ..air(EVENING)
        };
        assert!(height(&clouded) > 0.0);
        clouded.layers.banks = 0.0;
        assert!(height(&clouded) > 0.0);
        // Every octave's height, the far layers' too.
        let rows = clouded.rows(eye);
        assert!((0..drift::CLOUDS).all(|i| rows[CLOUDS_AT + 2 * i + 1][2] > 0.0));
        let storm = Air {
            fair: 0.0,
            ..clouded
        };
        assert!((amount(&storm) - STORM_PUFFS).abs() < 1e-6 && height(&storm) > 0.0);
        let least = |air: &Air| air.rows(eye)[MIRROR_ROW - 4][2..4].to_vec();
        assert_eq!(least(&storm), [STORM_SHUT.0, STORM_SHUT.1]);
        assert_eq!(least(&clouded), [0.1, 0.5]);
        assert!(
            height(&Air {
                drift: 0.0,
                ..clouded
            }) == 0.0
        );
        let none = Air {
            puffs: Puffs {
                spread: 0.0,
                ..puffs
            },
            ..clouded
        };
        assert!(height(&none) == 0.0);
        assert!(amount(&none) == 0.0 && amount(&clouded) == 1.0);
        // Half the spread is the same field counting half, so clouds come with the weather
        // without a jump; twice the spread is a field twice as tall, counting in full.
        let spread = |spread: f32| Air {
            puffs: Puffs { spread, ..puffs },
            ..clouded
        };
        assert_eq!(spread(0.5).rows(eye)[CLOUDS_AT + 1], rows[CLOUDS_AT + 1]);
        assert!((amount(&spread(0.5)) - 0.5).abs() < 1e-6);
        assert!((height(&spread(2.0)) - 2.0 * height(&clouded)).abs() < 1e-6);
        assert!(amount(&spread(2.0)) == 1.0);
        // Left to itself the mist between the windows is as much thicker as they take away:
        // the near layers' mean thickness with clouds is their own.
        let (least, mean, thick) = (0.1, rows[MIRROR_ROW - 2][2], rows[MIRROR_ROW - 3][3]);
        assert!((least + (thick - least) * mean - 1.0).abs() < 1e-5 && thick > 1.0);
        assert!(spread(2.0).rows(eye)[MIRROR_ROW - 2][2] < mean);
        assert_eq!(rows[MIRROR_ROW - 1][2], 1200.0);
        // A window open under the mean is shut half the time, one open far under it nearly always.
        assert!((mean_shut((-0.4, 0.4)) - 0.5).abs() < 0.01);
        assert!(mean_shut((-3.0, -2.5)) > 0.98);
        let counts = rows[MIRROR_ROW - 2];
        assert!((counts[2] - mean_shut((-1.0, -0.2))).abs() < 1e-6 && counts[2] > 0.7);
        assert_eq!(rows[MIRROR_ROW - 1][..2], [240.0, 1100.0]);
    }

    /// The small clouds are whole for all that goes on land, nearly so on the fastest mount, and
    /// next to nothing on a flight.
    #[test]
    fn a_flight_leaves_the_small_clouds_behind() {
        assert_eq!(puffs_passed(0.0), 1.0);
        assert_eq!(puffs_passed(7.0), 1.0);
        assert!(puffs_passed(14.0) > 0.8);
        assert!((puffs_passed(32.0) - PASSED).abs() < 1e-6);
        assert!((0..40).all(|i| puffs_passed(i as f32) >= puffs_passed(i as f32 + 1.0)));
    }

    #[test]
    fn the_small_clouds_are_whole_by_day_and_fainter_by_night() {
        assert_eq!(puffs_kept(night(0.6)), 1.0);
        assert!((puffs_kept(night(-0.5)) - PUFFS_NIGHT).abs() < 1e-6);
    }

    #[test]
    fn by_night_the_mist_takes_the_colour_of_the_sky() {
        let zone = Zone {
            fog: [0.2, 0.3, 0.4],
            sunlight: [1.0, 0.8, 0.6],
            sun_height: -0.5,
            storm: 0.0,
            thick: 1.0,
            tall: 1.0,
            low: 0.0,
        };
        let sky = [0.30, 0.10, 0.20];
        let day = zone.layers().meet_sky(sky, night(0.6), MEET_SKY);
        assert_eq!(day.of[FAR].shade, zone.layers().of[FAR].shade);
        let dark = zone.layers().meet_sky(sky, night(-0.5), MEET_SKY);
        for (got, (own, sky)) in dark.of[FAR]
            .shade
            .iter()
            .zip(zone.layers().of[FAR].shade.iter().zip(sky))
        {
            assert!((got - (own + (sky - own) * MEET_SKY)).abs() < 1e-6);
        }
    }

    /// Pink and violet lose most of their colour and keep their brightness; every other hue is
    /// handed back as it came.
    #[test]
    fn only_pink_and_violet_turn_grey() {
        let spread = |c: [f32; 3]| c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
        for pink in [[0.98, 0.62, 1.0], [0.55, 0.33, 0.88]] {
            let grey = greyed(pink, 1.0);
            assert!(spread(grey) < 0.5 * spread(pink), "{pink:?} {grey:?}");
            let bright = |c: [f32; 3]| 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
            assert!((bright(grey) - bright(pink)).abs() < 1e-5);
            assert_eq!(greyed(pink, 0.0), pink);
        }
        for other in [[0.9, 0.5, 0.2], [0.2, 0.6, 0.3], [0.3, 0.5, 0.9], [0.0; 3]] {
            assert_eq!(greyed(other, 1.0), other);
        }
    }
}
