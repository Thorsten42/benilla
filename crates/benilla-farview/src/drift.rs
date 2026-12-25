//! tortoise: the mist's banks. The broad layer and the low sheet do not lie evenly: banks a few
//! hundred yards wide travel with the wind, so a view opens, and a while later a bank covers it
//! again.
//!
//! The banks are a field over the map with the mean 1, the layers' thickness at a place against
//! their own. It is a sum of [`WAVES`] plane waves in two patterns, each carried by a wind of its
//! own, so the patterns move through each other and no moment comes back. Waves, because the mean
//! of a wave along a straight way has a closed form: the mist needs how thick the banks are
//! between the eye and a surface, and `air.wgsl`'s `banks` gets it with no step and no map, the
//! same in every shader. Twelve waves of differing lengths and directions look like noise from
//! above, and over a way of thousands of yards they even out about as noise does.
//!
//! A wave is not a sine but two parabolas of a sine's height and nearly its roundness ([`shape`]):
//! every corner of every surface in view sums all the waves, the open sky's rim every pixel, and
//! a sine costs the graphics chip several times what a fraction and three products do.
//! Everything here counts in turns of a wave, not radians.
//!
//! Besides the banks there are clear spells ([`Banks::clear`]): every twenty minutes or so the
//! mist of a whole neighbourhood thins for a few minutes and comes back, as on a fine day it does.
//! They are three waves many miles long that run on by the clock alone, so they need no place in the
//! shader: a view lies within one stretch of them, and the frame takes their height at the eye.

/// How many waves the field is made of.
pub const WAVES: usize = 12;
/// How many of them a pattern has; the first pattern holds the long waves.
const IN_PATTERN: usize = WAVES / 2;

/// The shortest and the longest wave of each pattern, yards from crest to crest: a bank is about
/// half of that across.
const LENGTHS: [(f32, f32); 2] = [(620.0, 1400.0), (300.0, 620.0)];
/// How much the second pattern counts against the first.
const SECOND: f32 = 0.75;
/// The winds that carry the two patterns in clear weather, yards a second along x and z.
pub const WINDS: [[f32; 2]; 2] = [[2.8, 1.0], [2.0, 3.6]];
/// The most a wave runs on by itself, turns a second: banks grow and pass away as they travel.
const OWN: f32 = 0.001;
/// The shortest stretch of a wave a way's mean is taken over, in turns. A way that runs along a
/// crest crosses none of the wave, and the mean over nothing has no closed form: it takes the
/// hundredth of a turn round its middle, a few yards of the wave.
pub const LEAST_SPAN: f32 = 0.01;

// The rows hold four waves each.
const _: () = assert!(WAVES.is_multiple_of(4));

/// The mean of [`shape`]'s square.
const SQUARE: f32 = 8.0 / 15.0;

/// How many slow waves the clear spells are made of.
const SPELL_WAVES: usize = 3;
/// Their lengths in yards, crest to crest: a spell is the same over all a view shows, and a
/// flight does not blink through them.
const SPELL_LENGTHS: [f32; SPELL_WAVES] = [19_000.0, 27_000.0, 41_000.0];
/// The minutes each takes for a turn. They share no measure, so no day's spells are another's.
const SPELL_MINUTES: [f64; SPELL_WAVES] = [11.0, 17.0, 26.0];
/// The height of the slow waves' sum, in spreads, at which the mist begins to thin, and the height
/// at which it has thinned all it will: a spell about every 22 minutes that lasts about four, a
/// fifth of the time in all.
const SPELL: (f32, f32) = (0.6, 1.2);
/// The share of the near mist a clear spell takes away at its height.
pub const CLEARS: f32 = 0.85;
/// The share of the far haze and the glow that goes with it.
pub const CLEARS_FAR: f32 = 0.65;

/// One wave of the field.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wave {
    /// Turns per yard along x and z.
    pub turn: [f32; 2],
    /// Its height in a field whose spread is 1.
    pub height: f32,
    /// Turns a second it runs on by itself.
    pub own: f32,
}

/// A wave's height at the share `p` of a turn, a turn being one length of the wave: up over the
/// first half, down over the second, between 1 and -1 as a sine and with no mean.
pub fn shape(p: f32) -> f32 {
    let t = 2.0 * (p - p.floor()) - 1.0;
    4.0 * t * (1.0 - t.abs())
}

/// [`shape`] added up from a turn's start to `p`, in turns: `air.wgsl`'s `swell`. It comes back
/// to where it began with every turn, so the sum between any two places is one difference.
fn swell(p: f32) -> f32 {
    let t = 2.0 * (p - p.floor()) - 1.0;
    t * t * (1.0 - t.abs() * (2.0 / 3.0))
}

/// The fractional part of `i` golden ratios: numbers that never fall into step.
fn scatter(i: usize) -> f32 {
    (i as f32 * 0.618_034).fract()
}

/// The field's waves, the same in every session. Within a pattern the directions are spread over
/// the half turn and the lengths over the pattern's span, each a little off its place.
pub fn waves() -> [Wave; WAVES] {
    let mut waves = std::array::from_fn(|i| {
        let (p, j) = (i / IN_PATTERN, i % IN_PATTERN);
        let (short, long) = LENGTHS[p];
        // Neighbours in direction are not neighbours in length.
        let rank = (j * 5 + 2 * p) % IN_PATTERN;
        let length =
            short * (long / short).powf((rank as f32 + scatter(i + 3)) / IN_PATTERN as f32);
        let angle = std::f32::consts::PI
            * ((j as f32 + 0.7 * (scatter(i + 7) - 0.5)) / IN_PATTERN as f32 + 0.37 * p as f32);
        let k = 1.0 / length;
        Wave {
            turn: [k * angle.cos(), k * angle.sin()],
            height: (length / 600.0).sqrt() * if p == 0 { 1.0 } else { SECOND },
            own: OWN * (2.0 * scatter(i + 11) - 1.0),
        }
    });
    // A sum of such waves of the heights h has the spread sqrt(sum h² * 8 / 15).
    let spread = (waves.iter().map(|w| w.height * w.height).sum::<f32>() * SQUARE).sqrt();
    for w in &mut waves {
        w.height /= spread;
    }
    waves
}

/// Where the banks are: each wave's phase at the map's origin, in turns.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Banks {
    phase: [f64; WAVES],
    /// The slow waves' phases at the map's origin, in turns.
    slow: [f64; SPELL_WAVES],
}

impl Default for Banks {
    fn default() -> Self {
        Self::at(0.0, 0.0)
    }
}

impl Banks {
    /// The banks `secs` after their start, under the winds of a `storm` (0 to 1) all that time.
    pub fn at(secs: f64, storm: f32) -> Self {
        let mut banks = Self {
            phase: std::array::from_fn(|i| f64::from(scatter(i + 17))),
            slow: std::array::from_fn(|i| f64::from(scatter(i + 29))),
        };
        banks.advance(secs, storm);
        banks
    }

    /// `dt` seconds on. A storm's wind is up to two and a half times the usual.
    pub fn advance(&mut self, dt: f64, storm: f32) {
        let gust = f64::from(1.0 + 1.5 * storm.clamp(0.0, 1.0));
        for (i, (w, phase)) in waves().iter().zip(&mut self.phase).enumerate() {
            let wind = WINDS[i / IN_PATTERN];
            let carried = f64::from(w.turn[0] * wind[0] + w.turn[1] * wind[1]) * gust;
            *phase = (*phase + (f64::from(w.own) - carried) * dt).rem_euclid(1.0);
        }
        for (slow, minutes) in self.slow.iter_mut().zip(SPELL_MINUTES) {
            *slow = (*slow + dt / (60.0 * minutes)).rem_euclid(1.0);
        }
    }
    /// How far a clear spell has thinned the mist at `x` and `z`, 0 to 1: 0 nearly all the time,
    /// and towards 1 for a few minutes when the three slow waves rise together.
    pub fn clear(&self, [x, z]: [f32; 2]) -> f32 {
        let sum: f32 = (0..SPELL_WAVES)
            .map(|i| {
                let angle = std::f32::consts::PI * (i as f32 + scatter(i + 5)) / SPELL_WAVES as f32;
                let k = 1.0 / SPELL_LENGTHS[i];
                let here = self.slow[i]
                    + f64::from(k * angle.cos()) * f64::from(x)
                    + f64::from(k * angle.sin()) * f64::from(z);
                shape(here.rem_euclid(1.0) as f32)
            })
            .sum();
        let height = sum / (SPELL_WAVES as f32 * SQUARE).sqrt();
        let t = ((height - SPELL.0) / (SPELL.1 - SPELL.0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    /// The rows of `air.wgsl`'s `Air::banks` for an eye at `x` and `z`, four waves to four rows:
    /// the waves' turns per yard along x, the same along z, their phases at the eye, and their
    /// heights in a field of the spread `amount`.
    pub fn rows(&self, [x, z]: [f32; 2], amount: f32) -> [[f32; 4]; WAVES] {
        let mut rows = [[0.0; 4]; WAVES];
        for (i, w) in waves().iter().enumerate() {
            let here = self.phase[i]
                + f64::from(w.turn[0]) * f64::from(x)
                + f64::from(w.turn[1]) * f64::from(z);
            // Wrapped where it still has all its digits, to the half turn either way.
            let here = (here + 0.5).rem_euclid(1.0) - 0.5;
            let (first, at) = (i - i % 4, i % 4);
            rows[first][at] = w.turn[0];
            rows[first + 1][at] = w.turn[1];
            rows[first + 2][at] = here as f32;
            rows[first + 3][at] = w.height * amount.max(0.0);
        }
        rows
    }
}

/// The rows' waves one by one: turns per yard along x and z, the phase at the eye, the height.
fn each(rows: &[[f32; 4]; WAVES]) -> impl Iterator<Item = [f32; 4]> + '_ {
    (0..WAVES).map(|i| {
        let (first, at) = (i - i % 4, i % 4);
        [0, 1, 2, 3].map(|row| rows[first + row][at])
    })
}

/// The field at a place `x` and `z` from the eye the `rows` are for.
pub fn field(rows: &[[f32; 4]; WAVES], [x, z]: [f32; 2]) -> f32 {
    1.0 + each(rows)
        .map(|w| w[3] * shape(w[2] + w[0] * x + w[1] * z))
        .sum::<f32>()
}

/// The least of their own thickness the layers keep in a gap between two banks.
pub const LEAST: f32 = 0.04;

/// `air.wgsl`'s `banks`, line for line: how thick the banks are on the part of a way from the
/// share `from` of it to the share `to`, against the layers' own thickness. `flat` is the way
/// along x and z.
pub fn mean(rows: &[[f32; 4]; WAVES], flat: [f32; 2], from: f32, to: f32) -> f32 {
    if rows[3][0] == 0.0 {
        return 1.0;
    }
    let sum: f32 = each(rows)
        .map(|w| {
            let turn = w[0] * flat[0] + w[1] * flat[1];
            let crossed = turn * (to - from);
            let wide = crossed.abs().max(LEAST_SPAN);
            let low = w[2] + turn * from + 0.5 * (crossed - wide);
            w[3] * (swell(low + wide) - swell(low)) / wide
        })
        .sum();
    (1.0 + sum).max(LEAST)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wave's shape is a sine's within a seventeenth of its height, has no mean, and its sum
    /// from a turn's start is the sum of small steps and closes with the turn.
    #[test]
    fn the_shape_is_nearly_a_sine_and_its_sum_closes() {
        const STEPS: usize = 10_000;
        let (mut sum, mut square, mut off) = (0.0f64, 0.0f64, 0.0f32);
        for n in 0..STEPS {
            let p = (n as f32 + 0.5) / STEPS as f32;
            let v = shape(p);
            off = off.max((v + (std::f32::consts::TAU * p).sin()).abs());
            sum += f64::from(v) / STEPS as f64;
            square += f64::from(v * v) / STEPS as f64;
            assert!((swell(p + 0.5 / STEPS as f32) - swell(0.0) - sum as f32).abs() < 1e-4);
        }
        assert!(off < 0.06, "{off}");
        assert!(sum.abs() < 1e-6 && (square - f64::from(SQUARE)).abs() < 1e-6);
        assert!(
            (swell(1.0) - swell(0.0)).abs() < 1e-6 && (swell(-3.25) - swell(0.75)).abs() < 1e-6
        );
        assert_eq!(shape(0.75), 1.0);
    }

    /// Over the land the banks even out to the layers' own thickness, and they are as uneven as
    /// asked for: gaps and banks each take about a tenth of it at the amount 0.55.
    #[test]
    fn the_field_has_the_mean_one_and_the_spread_asked_for() {
        let rows = Banks::default().rows([0.0, 0.0], 0.55);
        let (mut sum, mut square, mut gaps, mut thick, mut n) = (0.0f64, 0.0f64, 0, 0, 0);
        for ix in -200..200 {
            for iz in -200..200 {
                let v = f64::from(field(&rows, [ix as f32 * 37.0, iz as f32 * 37.0]));
                sum += v;
                square += v * v;
                gaps += usize::from(v < 0.3);
                thick += usize::from(v > 1.7);
                n += 1;
            }
        }
        let mean = sum / f64::from(n);
        let spread = (square / f64::from(n) - mean * mean).sqrt();
        assert!((mean - 1.0).abs() < 0.02, "{mean}");
        assert!((spread - 0.55).abs() < 0.03, "{spread}");
        let share = |count: usize| count as f64 / f64::from(n);
        assert!((0.05..0.16).contains(&share(gaps)), "{}", share(gaps));
        assert!((0.05..0.16).contains(&share(thick)), "{}", share(thick));
    }

    /// What the shader takes for the banks along a way is the sum of small steps through the
    /// field, for a way's whole length and for a part of it, near and far, along a crest and
    /// across it, wherever the eye stands.
    #[test]
    fn the_mean_along_a_way_is_the_sum_of_small_steps() {
        const STEPS: usize = 20_000;
        let banks = Banks::at(1234.5, 0.0);
        let mut worst = 0.0f32;
        for eye in [
            [0.0f32, 0.0],
            [-9460.0, 61.0],
            [6420.0, 478.0],
            [16000.0, -16000.0],
        ] {
            let rows = banks.rows(eye, 0.4);
            for flat in [
                [3.0f32, 4.0],
                [150.0, -80.0],
                [-420.0, 10.0],
                [900.0, 900.0],
                [-3000.0, 5200.0],
                [7600.0, 300.0],
            ] {
                for (from, to) in [(0.0f32, 1.0f32), (0.0, 0.3), (0.85, 1.0), (0.4, 0.4)] {
                    let stepped: f64 = (0..STEPS)
                        .map(|n| from + (to - from) * (n as f32 + 0.5) / STEPS as f32)
                        .map(|t| f64::from(field(&rows, [flat[0] * t, flat[1] * t])))
                        .sum::<f64>()
                        / STEPS as f64;
                    // A gap keeps the least, as the shader's does.
                    let stepped = (stepped as f32).max(LEAST);
                    let got = mean(&rows, flat, from, to);
                    worst = worst.max((got - stepped).abs());
                    assert!(
                        (got - stepped).abs() < 2e-3,
                        "eye {eye:?} way {flat:?} {from}..{to}: {got} against {stepped}"
                    );
                }
            }
        }
        assert!(worst > 0.0);
    }

    /// The rows of two eyes describe one field: the banks are anchored in the world, so a step of
    /// the eye moves nothing.
    #[test]
    fn the_banks_stand_in_the_world_not_round_the_eye() {
        let banks = Banks::at(77.0, 0.3);
        let (a, b) = ([6400.0f32, 500.0], [6460.0f32, 420.0]);
        let (from_a, from_b) = (banks.rows(a, 0.5), banks.rows(b, 0.5));
        for there in [[6000.0f32, 900.0], [7100.0, -300.0]] {
            let seen_a = field(&from_a, [there[0] - a[0], there[1] - a[1]]);
            let seen_b = field(&from_b, [there[0] - b[0], there[1] - b[1]]);
            assert!((seen_a - seen_b).abs() < 2e-3, "{seen_a} {seen_b}");
        }
    }

    /// A pattern travels with its wind: what stood at a place stands a second later where the wind
    /// has carried it, but for the little each wave runs on by itself. A storm carries it faster.
    #[test]
    fn a_pattern_travels_with_its_wind() {
        let before = Banks::at(500.0, 0.0);
        for (storm, gust) in [(0.0f32, 1.0f32), (1.0, 2.5)] {
            let mut after = before;
            after.advance(1.0, storm);
            let waves = waves();
            for (i, w) in waves.iter().enumerate() {
                let wind = WINDS[i / IN_PATTERN].map(|v| v * gust);
                let carried = f64::from(w.turn[0] * wind[0] + w.turn[1] * wind[1]);
                let moved = (after.phase[i] + carried - before.phase[i]).rem_euclid(1.0);
                let off = moved.min(1.0 - moved);
                assert!((off - f64::from(w.own.abs())).abs() < 1e-6, "{i}: {off}");
            }
        }
    }

    /// A clear spell comes now and then, lasts minutes, and is the same over a view: at a place
    /// the mist is thinned by half or more for a tenth to a quarter of a day, in spells of two to
    /// eight minutes that begin 10 to 40 minutes apart on average, and 400 yd on it is thinned
    /// alike.
    #[test]
    fn clear_spells_come_now_and_then_and_last_minutes() {
        const STEP: f64 = 5.0;
        let at = [6420.0f32, 818.0];
        let mut banks = Banks::at(0.0, 0.0);
        let (mut clear, mut begun, mut was, mut apart) = (0u32, 0u32, false, 0.0f32);
        let steps = (86_400.0 / STEP) as u32;
        for _ in 0..steps {
            banks.advance(STEP, 0.0);
            let here = banks.clear(at);
            assert!((0.0..=1.0).contains(&here));
            apart = apart.max((here - banks.clear([at[0] + 400.0, at[1]])).abs());
            let now = here > 0.5;
            clear += u32::from(now);
            begun += u32::from(now && !was);
            was = now;
        }
        let share = clear as f32 / steps as f32;
        assert!((0.10..0.25).contains(&share), "{share}");
        let every = 1440.0 / begun as f32;
        assert!((10.0..40.0).contains(&every), "{every}");
        let lasts = share * 1440.0 / begun as f32;
        assert!((2.0..8.0).contains(&lasts), "{lasts}");
        assert!(apart < 0.5, "{apart}");
    }

    /// With no banks asked for the mist is today's, and a gap between banks never goes below the
    /// least.
    #[test]
    fn no_amount_is_no_banks_and_a_gap_keeps_a_little() {
        let still = Banks::default().rows([10.0, 20.0], 0.0);
        assert_eq!(mean(&still, [500.0, 300.0], 0.0, 1.0), 1.0);
        let wild = Banks::default().rows([0.0, 0.0], 3.0);
        let least = (0..400)
            .map(|i| {
                mean(
                    &wild,
                    [(i as f32 * 0.7).cos() * 5.0, (i as f32 * 0.7).sin() * 5.0],
                    0.0,
                    1.0 + i as f32,
                )
            })
            .fold(f32::MAX, f32::min);
        assert_eq!(least, LEAST);
    }

    /// No two waves are alike, a pattern's waves point all round, and the second pattern is the
    /// finer one.
    #[test]
    fn the_waves_differ() {
        let w = waves();
        let length = |w: &Wave| 1.0 / w.turn[0].hypot(w.turn[1]);
        for p in 0..2 {
            let mut angles: Vec<f32> = w[p * IN_PATTERN..][..IN_PATTERN]
                .iter()
                .map(|w| {
                    w.turn[1]
                        .atan2(w.turn[0])
                        .rem_euclid(std::f32::consts::PI)
                        .to_degrees()
                })
                .collect();
            angles.sort_by(f32::total_cmp);
            for pair in angles.windows(2) {
                assert!((12.0..50.0).contains(&(pair[1] - pair[0])), "{angles:?}");
            }
            for wave in &w[p * IN_PATTERN..][..IN_PATTERN] {
                let l = length(wave);
                assert!(l >= LENGTHS[p].0 * 0.99 && l <= LENGTHS[p].1 * 1.01, "{l}");
            }
        }
        let spread = (w.iter().map(|w| w.height * w.height).sum::<f32>() * SQUARE).sqrt();
        assert!((spread - 1.0).abs() < 1e-5);
    }
}
