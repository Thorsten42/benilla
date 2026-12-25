//! tortoise: thunderstorms. 1.12's weather is fine, rain, snow or a sandstorm at a strength
//! (`SMSG_WEATHER`), and its rain never thunders; later clients have a thunderstorm of their own.
//! With the `thunder` CVar on, heavy rain strikes: a strike is two or three pulses of light within
//! a third of a second, which the frame's light takes ([`Thunder::flash`]), and its thunder
//! follows by its distance at the speed of sound ([`Thunderclap`]). The sky draws the brightest
//! strike's channel where it fell ([`Thunder::bolt`]). Off, the reference, nothing here runs and
//! the light is the reference's.
//!
//! Deviation (tortoise, the `thunder` CVar): lightning and thunder in heavy rain, because the
//! reference has none and a storm without them is only a darker rain; off by default.

use bevy::prelude::*;

use super::{WeatherKind, WeatherState};

/// The rain's strength (the ramped wire grade) from which it thunders. vmangos grades a heavy
/// rain from 0.7 up.
const FROM: f32 = 0.7;
/// The mean seconds between two strikes, at [`FROM`] and in the heaviest rain.
const GAP: (f32, f32) = (26.0, 9.0);
/// How far off a strike falls, yards.
const RANGE: (f32, f32) = (150.0, 2600.0);
/// The speed of sound, yards a second.
const SOUND: f32 = 375.0;
/// The thunder's recordings, the game's own four.
const CLAPS: u8 = 4;
/// The shapes a strike's channel is drawn in (`sun::bolt`).
pub(crate) const BOLT_SHAPES: u8 = 4;

/// A thunder that has reached the listener: the app's sound plays it.
#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub struct Thunderclap {
    /// 0 to 1: a near strike is loud.
    pub loudness: f32,
    /// Which of the four recordings, from 0.
    pub variant: u8,
}

/// One pulse of a strike: it begins `at` seconds into the strike, lasts `length` and is `height`
/// of the strike's power.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pulse {
    at: f32,
    length: f32,
    height: f32,
}

impl Pulse {
    /// Its light `t` seconds into the strike: up within a seventh of its length, then dying away.
    fn light(&self, t: f32) -> f32 {
        let u = (t - self.at) / self.length;
        if !(0.0..1.0).contains(&u) {
            return 0.0;
        }
        const RISE: f32 = 0.15;
        let fall = (1.0 - u) / (1.0 - RISE);
        self.height * (u / RISE).min(fall * fall)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Strike {
    /// When it struck, seconds of real time.
    at: f64,
    /// 0 to 1 by its distance.
    power: f32,
    pulses: [Pulse; 3],
    /// Where it fell: the way there along the ground (a unit vector) and how far, yards.
    toward: Vec3,
    yards: f32,
    /// Which of the [`BOLT_SHAPES`] its channel has.
    shape: u8,
}

/// A strike's channel for the sky to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bolt {
    /// The way to it along the ground, a unit vector.
    pub(crate) toward: Vec3,
    /// How far off it fell, yards.
    pub(crate) yards: f32,
    /// Its light, 0 to 1.
    pub(crate) light: f32,
    /// Which of the [`BOLT_SHAPES`].
    pub(crate) shape: u8,
}

/// The way along the ground at the compass bearing `degrees`, clockwise from north.
fn bearing(degrees: f32) -> Vec3 {
    let b = degrees.to_radians();
    // North is the map's +x, which is the scene's -z; east the scene's +x.
    Vec3::new(b.sin(), 0.0, -b.cos())
}

impl Strike {
    /// The last of its pulses is over this many seconds after it struck.
    fn length(&self) -> f32 {
        self.pulses
            .iter()
            .map(|p| p.at + p.length)
            .fold(0.0, f32::max)
    }

    fn light(&self, now: f64) -> f32 {
        let t = (now - self.at) as f32;
        self.power * self.pulses.iter().map(|p| p.light(t)).fold(0.0, f32::max)
    }

    /// Its channel at `now`. The channel itself is bright at any distance, where the light it
    /// throws on the sky falls off: a far one keeps four tenths of a near one's.
    fn bolt(&self, now: f64) -> Bolt {
        let t = (now - self.at) as f32;
        let pulse = self.pulses.iter().map(|p| p.light(t)).fold(0.0, f32::max);
        Bolt {
            toward: self.toward,
            yards: self.yards,
            light: (pulse * (0.4 + 0.6 * self.power)).min(1.0),
            shape: self.shape,
        }
    }
}

/// The storm's lightning: when the next strike falls, the strikes alight and the thunders on
/// their way.
#[derive(Resource, Default)]
pub struct Thunder {
    /// The light of this frame's strikes, 0 to 1: lighting adds it to the sky, the clouds, the
    /// fog and the ambient light.
    pub(crate) flash: f32,
    /// The channel of the brightest strike alight, for the sky to draw (`sun::bolt`).
    pub(crate) bolt: Option<Bolt>,
    /// The generator's state; 0 until the first roll seeds it from the clock.
    seed: u32,
    /// When the next strike falls; `None` while it does not thunder.
    next: Option<f64>,
    strikes: Vec<Strike>,
    /// Each with the second it arrives.
    claps: Vec<(f64, Thunderclap)>,
}

/// How strongly it thunders, 0 to 1, for a rain of the ramped grade `a`.
fn storm(kind: WeatherKind, a: f32) -> f32 {
    if kind != WeatherKind::Rain {
        return 0.0;
    }
    ((a - FROM) / (1.0 - FROM)).clamp(0.0, 1.0)
}

/// The seconds to the next strike in a storm of the strength `storm` (above 0) for a `roll` of 0
/// to 1: from four tenths of the mean gap to sixteen tenths.
fn gap(storm: f32, roll: f32) -> f32 {
    (GAP.0 + (GAP.1 - GAP.0) * storm) * (0.4 + 1.2 * roll)
}

/// A strike's power and its thunder's loudness at `yards`: full next to the eye, a quarter and a
/// tenth at the far end.
fn reach(yards: f32) -> (f32, f32) {
    let t = ((yards - RANGE.0) / (RANGE.1 - RANGE.0)).clamp(0.0, 1.0);
    (1.0 - 0.75 * t.sqrt(), 0.1 + 0.9 * (1.0 - t) * (1.0 - t))
}

impl Thunder {
    /// xorshift32, 0 to 1.
    fn roll(&mut self, now: f64) -> f32 {
        if self.seed == 0 {
            self.seed = (now.to_bits() as u32) ^ ((now.to_bits() >> 32) as u32) | 1;
        }
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        (self.seed >> 8) as f32 / (1u32 << 24) as f32
    }

    /// A strike at `now`: two or three pulses, its power by a distance it draws, and its thunder
    /// under way.
    fn strike(&mut self, now: f64) {
        let far = self.roll(now);
        // More land lies far off than near: the square root spreads strikes evenly over it.
        let yards = RANGE.0 + (RANGE.1 - RANGE.0) * far.sqrt();
        let (power, loudness) = reach(yards);
        let mut at = 0.0;
        let mut pulses = [Pulse {
            at: 0.0,
            length: 0.0,
            height: 0.0,
        }; 3];
        let count = if self.roll(now) < 0.35 { 2 } else { 3 };
        for (i, pulse) in pulses.iter_mut().enumerate().take(count) {
            let length = 0.06 + 0.10 * self.roll(now);
            *pulse = Pulse {
                at,
                // The last one lingers.
                length: if i + 1 == count {
                    length + 0.12
                } else {
                    length
                },
                height: if i == 0 {
                    1.0
                } else {
                    0.45 + 0.55 * self.roll(now)
                },
            };
            // The next one begins before this one is out.
            at += length * (0.5 + 0.45 * self.roll(now));
        }
        let variant = ((self.roll(now) * f32::from(CLAPS)) as u8).min(CLAPS - 1);
        let toward = bearing(360.0 * self.roll(now));
        let shape = ((self.roll(now) * f32::from(BOLT_SHAPES)) as u8).min(BOLT_SHAPES - 1);
        self.strikes.push(Strike {
            at: now,
            power,
            pulses,
            toward,
            yards,
            shape,
        });
        self.claps.push((
            now + f64::from(yards / SOUND),
            Thunderclap { loudness, variant },
        ));
    }

    /// One frame at `now`, real seconds: strikes that are due fall, strikes that are over go, and
    /// [`Self::flash`] is the light of the rest. The thunders that have arrived come back. `storm`
    /// is how strongly it thunders, 0 for not at all: then no new strike falls, and what is alight
    /// or under way still ends.
    fn step(&mut self, now: f64, storm: f32) -> Vec<Thunderclap> {
        if storm > 0.0 {
            match self.next {
                None => {
                    let roll = self.roll(now);
                    self.next = Some(now + f64::from(gap(storm, roll)));
                }
                Some(due) if due <= now => {
                    self.strike(now);
                    let roll = self.roll(now);
                    self.next = Some(now + f64::from(gap(storm, roll)));
                }
                Some(_) => {}
            }
        } else {
            self.next = None;
        }
        self.strikes.retain(|s| now - s.at < f64::from(s.length()));
        self.flash = self
            .strikes
            .iter()
            .map(|s| s.light(now))
            .fold(0.0, f32::max)
            .min(1.0);
        self.bolt = self
            .strikes
            .iter()
            .max_by(|a, b| a.light(now).total_cmp(&b.light(now)))
            .map(|s| s.bolt(now))
            .filter(|b| b.light > 0.0);
        let mut arrived = Vec::new();
        self.claps.retain(|(due, clap)| {
            let here = *due <= now;
            if here {
                arrived.push(*clap);
            }
            !here
        });
        arrived
    }
}

/// What a strike lights and how much of it, at a flash of 1: the colour it mixes towards and
/// the share. The clouds light up most and the sky behind them, the fog between a little less;
/// the ground takes it through the ambient light alone, which is only a part of its light, so
/// its larger share shows less. The sunlight keeps its side, a strike has none. The shares are
/// set so that the nearest strike turns a storm's sky a bright blue-grey and not white: the
/// clouds' own glow comes on top.
const SKY: ([f32; 3], f32) = ([0.80, 0.85, 1.0], 0.35);
const CLOUDS: ([f32; 3], f32) = ([0.85, 0.89, 1.0], 0.42);
const FOG: ([f32; 3], f32) = ([0.80, 0.85, 1.0], 0.32);
const GROUND: ([f32; 3], f32) = ([0.75, 0.80, 1.0], 0.45);

fn toward(c: [f32; 3], (to, share): ([f32; 3], f32), flash: f32) -> [f32; 3] {
    let t = share * flash;
    std::array::from_fn(|i| c[i] + (to[i] - c[i]) * t)
}

/// The frame's light under a strike of the light `flash` (above 0, to 1). The mist takes its
/// colours from the fog's and so lights up with it.
pub(crate) fn lit(light: &mut crate::lighting::WowLighting, flash: f32) {
    for stop in &mut light.sky {
        *stop = toward(*stop, SKY, flash);
    }
    for colour in &mut light.cloud_colors {
        *colour = toward(*colour, CLOUDS, flash);
    }
    light.fog_color = toward(light.fog_color, FOG, flash);
    light.ambient = toward(light.ambient, GROUND, flash);
}

/// `$WOW_THUNDER_FLASH` (0 to 1) holds the light at one value for the session, for a picture of a
/// strike: a still has no time for one to fall.
fn pinned() -> Option<f32> {
    static PIN: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *PIN.get_or_init(|| {
        std::env::var("WOW_THUNDER_FLASH")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
    })
}

/// `$WOW_THUNDER_BOLT=<bearing>,<yards>[,<shape>]` holds a channel in the sky for the session, at
/// the compass bearing in degrees and that far off, for a picture of one; its light is
/// `$WOW_THUNDER_FLASH`'s, or full without.
fn pinned_bolt() -> Option<Bolt> {
    static PIN: std::sync::OnceLock<Option<Bolt>> = std::sync::OnceLock::new();
    *PIN.get_or_init(|| {
        let v = std::env::var("WOW_THUNDER_BOLT").ok()?;
        let mut parts = v.split(',').map(str::trim);
        let degrees = parts
            .next()?
            .parse::<f32>()
            .ok()
            .filter(|d| d.is_finite())?;
        let yards = parts
            .next()?
            .parse::<f32>()
            .ok()
            .filter(|y| y.is_finite())?;
        let shape = parts.next().and_then(|s| s.parse::<u8>().ok()).unwrap_or(0);
        Some(Bolt {
            toward: bearing(degrees),
            yards: yards.clamp(RANGE.0, RANGE.1),
            light: pinned().unwrap_or(1.0),
            shape: shape % BOLT_SHAPES,
        })
    })
}

/// The frame's lightning, after the weather's own tick and before lighting's resolve.
pub(super) fn thunder_tick(
    time: Res<Time<Real>>,
    view: Res<crate::view::ViewDistance>,
    weather: Res<WeatherState>,
    mut thunder: ResMut<Thunder>,
    mut claps: MessageWriter<Thunderclap>,
) {
    if !view.thunder {
        // Nothing alight, nothing under way: the reference's rain.
        if thunder.flash != 0.0
            || thunder.bolt.is_some()
            || thunder.next.is_some()
            || !thunder.claps.is_empty()
        {
            *thunder = Thunder {
                seed: thunder.seed,
                ..Default::default()
            };
        }
        return;
    }
    let now = time.elapsed_secs_f64();
    let before = thunder.flash;
    let storm = storm(weather.effect_kind, weather.intensity_a);
    // Stepped through a plain borrow, so the resource reads as changed only when its light is.
    let state = thunder.bypass_change_detection();
    for clap in state.step(now, storm) {
        claps.write(clap);
    }
    if let Some(flash) = pinned() {
        state.flash = flash;
    }
    if let Some(bolt) = pinned_bolt() {
        state.bolt = Some(bolt);
    }
    if state.flash != before {
        thunder.set_changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeded() -> Thunder {
        Thunder {
            seed: 0x2545_f491,
            ..Default::default()
        }
    }

    /// Only heavy rain thunders, and the heavier the more.
    #[test]
    fn only_heavy_rain_thunders() {
        assert_eq!(storm(WeatherKind::Rain, 0.5), 0.0);
        assert_eq!(storm(WeatherKind::Rain, FROM), 0.0);
        assert!(storm(WeatherKind::Rain, 0.85) > 0.4);
        assert_eq!(storm(WeatherKind::Rain, 1.0), 1.0);
        for kind in [WeatherKind::Fine, WeatherKind::Snow, WeatherKind::Sand] {
            assert_eq!(storm(kind, 1.0), 0.0);
        }
        assert!(gap(1.0, 0.5) < gap(0.1, 0.5));
        assert!(gap(1.0, 0.0) >= 3.0, "strikes never come in a volley");
    }

    /// A pulse is dark before and after, rises fast and dies away.
    #[test]
    fn a_pulse_rises_fast_and_dies_away() {
        let p = Pulse {
            at: 0.1,
            length: 0.2,
            height: 0.8,
        };
        assert_eq!(p.light(0.09), 0.0);
        assert_eq!(p.light(0.31), 0.0);
        assert!((p.light(0.1 + 0.2 * 0.15) - 0.8).abs() < 1e-4);
        assert!(p.light(0.2) < 0.8 && p.light(0.2) > p.light(0.28));
    }

    /// An hour of the heaviest storm: strikes about every nine seconds, each over within two
    /// thirds of a second, the light never past 1, and every thunder arrives once, later the
    /// farther off, near ones loud.
    #[test]
    fn a_storm_strikes_and_every_thunder_arrives() {
        let mut thunder = seeded();
        let (mut strikes, mut claps, mut lit, mut was_dark) = (0, 0, 0u32, true);
        let mut loud = (1.0f32, 0.0f32);
        for frame in 0..(3600 * 60) {
            let now = f64::from(frame) / 60.0;
            for clap in thunder.step(now, 1.0) {
                claps += 1;
                assert!(clap.variant < CLAPS);
                loud = (loud.0.min(clap.loudness), loud.1.max(clap.loudness));
            }
            assert!((0.0..=1.0).contains(&thunder.flash));
            for s in &thunder.strikes {
                assert!(s.length() < 0.67, "{s:?}");
            }
            if thunder.flash > 0.0 {
                lit += 1;
                if was_dark {
                    strikes += 1;
                }
            }
            was_dark = thunder.flash == 0.0;
        }
        assert!((300..=520).contains(&strikes), "{strikes} strikes");
        // The last strikes' thunders may still be under way.
        assert!(
            (strikes - 2..=strikes).contains(&claps),
            "{claps} of {strikes}"
        );
        // Alight for a few hundredths of the time.
        assert!(lit < 3600 * 60 / 12, "{lit} frames alight");
        assert!(loud.0 >= 0.1 && loud.0 < 0.3 && loud.1 > 0.8, "{loud:?}");
    }

    /// When the rain lets up no new strike falls, and what is under way still ends.
    #[test]
    fn a_storm_that_ends_strikes_no_more() {
        let mut thunder = seeded();
        let mut now = 0.0;
        while thunder.claps.is_empty() {
            now += 1.0 / 60.0;
            thunder.step(now, 1.0);
        }
        let mut heard = 0;
        for _ in 0..(20 * 60) {
            now += 1.0 / 60.0;
            heard += thunder.step(now, 0.0).len();
        }
        assert_eq!(heard, 1);
        assert_eq!(thunder.flash, 0.0);
        assert!(thunder.next.is_none() && thunder.strikes.is_empty());
    }

    /// A strike mixes every light towards its own blue-white, the clouds most and the fog
    /// least, and no light leaves the frame as it was.
    #[test]
    fn a_strike_lights_towards_its_blue_white() {
        assert_eq!(toward([0.2; 3], SKY, 0.0), [0.2; 3]);
        let sky = toward([0.1; 3], SKY, 1.0);
        let clouds = toward([0.1; 3], CLOUDS, 1.0);
        let fog = toward([0.1; 3], FOG, 1.0);
        let ground = toward([0.1; 3], GROUND, 1.0);
        assert!(clouds[2] > sky[2] && sky[2] > fog[2]);
        for lit in [sky, clouds, fog, ground] {
            assert!(lit[2] > lit[0], "towards blue: {lit:?}");
            assert!(
                lit.iter().all(|v| (0.1..0.6).contains(v)),
                "never white: {lit:?}"
            );
        }
        // Half a flash is half the way.
        let half = toward([0.1; 3], SKY, 0.5);
        assert!((half[0] - (0.1 + sky[0]) / 2.0).abs() < 1e-6);
    }

    /// While a strike is alight the sky has its channel: at a bearing along the ground, within
    /// the strikes' range, in one of the shapes, and gone with the strike.
    #[test]
    fn a_strike_alight_has_its_channel() {
        let mut thunder = seeded();
        let (mut seen, mut shapes) = (0, [false; BOLT_SHAPES as usize]);
        for frame in 0..(600 * 60) {
            thunder.step(f64::from(frame) / 60.0, 1.0);
            assert_eq!(thunder.bolt.is_some(), thunder.flash > 0.0);
            let Some(bolt) = thunder.bolt else { continue };
            seen += 1;
            assert!((bolt.toward.length() - 1.0).abs() < 1e-5 && bolt.toward.y == 0.0);
            assert!((RANGE.0..=RANGE.1).contains(&bolt.yards));
            assert!(bolt.light > 0.0 && bolt.light <= 1.0);
            // The channel is brighter than the light its strike throws on the sky.
            assert!(bolt.light >= thunder.flash - 1e-6);
            shapes[usize::from(bolt.shape)] = true;
        }
        assert!(seen > 100 && shapes.iter().all(|s| *s), "{seen} {shapes:?}");
        // North is the scene's -z, east its +x.
        assert!((bearing(0.0) - Vec3::NEG_Z).length() < 1e-6);
        assert!((bearing(90.0) - Vec3::X).length() < 1e-6);
    }

    /// Near strikes are bright and loud, far ones a quarter as bright and faint.
    #[test]
    fn a_far_strike_is_dim_and_faint() {
        assert_eq!(reach(RANGE.0), (1.0, 1.0));
        let (power, loudness) = reach(RANGE.1);
        assert!((power - 0.25).abs() < 1e-6 && (loudness - 0.1).abs() < 1e-6);
    }
}
