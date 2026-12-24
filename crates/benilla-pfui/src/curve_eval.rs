//! The arithmetic of ClassicAPI's curves, in the single precision they compute in.
//!
//! - No points give 0 and one point its value. Below the first point or past the last the end
//!   point's value stands: a curve never extrapolates.
//! - Linear interpolates, Step takes the last point at or before x, and Cosine eases by
//!   `(1 - cos(t pi)) / 2`. Cubic is a uniform Catmull-Rom from the second point to the one before
//!   last, flat outside them, its two end points only steering it; below four points it is Cosine.
//! - A colour curve runs the same for each channel and packs the result by rounding to the nearest
//!   even byte with no clamp, so a Cubic overshoot wraps around.
//!
//! `curves.lua` keeps the points and reads the arguments.
//!
//! Follows ClassicAPI's `curve/Curve.cpp`.

use mlua::benilla_lua::table::Table;
use mlua::benilla_lua::vm::{LuaError, Vm};
use mlua::benilla_lua::Value;
use mlua::Lua;

const LINEAR: u8 = 0;
const STEP: u8 = 1;
const COSINE: u8 = 2;
const CUBIC: u8 = 3;

/// A channel byte's worth.
const UNIT: f32 = 1.0 / 255.0;
/// Where a packed colour (`0xAARRGGBB`) holds red, green, blue and alpha.
const SHIFTS: [u32; 4] = [16, 8, 0, 24];

/// Where an x falls on a curve.
#[derive(Debug, PartialEq)]
enum Place {
    /// On a point whose value stands as it is.
    On(usize),
    /// In the segment that ends at a point.
    Before(usize),
}

/// The points of one curve, by index from 0.
struct Points<X: Fn(usize) -> f32> {
    count: usize,
    kind: u8,
    at: X,
}

impl<X: Fn(usize) -> f32> Points<X> {
    fn cubic(&self) -> bool {
        self.kind == CUBIC && self.count >= 4
    }

    /// Where `x` falls, on a curve of one point at least.
    fn place(&self, x: f32) -> Place {
        let (first, last) = if self.cubic() {
            (1, self.count - 1)
        } else {
            (0, self.count)
        };
        // The first point past x.
        let (mut next, mut end) = (first, last);
        while next < end {
            let middle = next + (end - next) / 2;
            if x < (self.at)(middle) {
                end = middle;
            } else {
                next = middle + 1;
            }
        }
        if next == first {
            Place::On(first)
        } else if next == last || self.kind == STEP {
            Place::On(next - 1)
        } else {
            Place::Before(next)
        }
    }

    /// The value at `x` in the segment that ends at point `next`.
    fn blend(&self, next: usize, x: f32, value: impl Fn(usize) -> f32) -> f32 {
        let (start, wide) = ((self.at)(next - 1), (self.at)(next) - (self.at)(next - 1));
        let (a, b) = (value(next - 1), value(next));
        if self.cubic() {
            if wide <= 0.0 {
                return a;
            }
            let t = (x - start) / wide;
            let (before, after) = (value(next - 2), value(next + 1));
            let third = 1.5 * a - 0.5 * before - 1.5 * b + 0.5 * after;
            let second = before - 2.5 * a + 2.0 * b - 0.5 * after;
            return (third * t + second) * t * t + (0.5 * b - 0.5 * before) * t + a;
        }
        if wide <= 0.0 {
            return b;
        }
        let t = (x - start) / wide;
        match self.kind {
            LINEAR => t * (b - a) + a,
            COSINE | CUBIC => (1.0 - (t * std::f32::consts::PI).cos()) * 0.5 * (b - a) + a,
            _ => 0.0,
        }
    }
}

fn channel(color: u32, shift: u32) -> f32 {
    f32::from((color >> shift) as u8) * UNIT
}

fn scalar(points: &Points<impl Fn(usize) -> f32>, x: f32, value: impl Fn(usize) -> f32) -> f32 {
    if points.count == 0 {
        return 0.0;
    }
    match points.place(x) {
        Place::On(i) => value(i),
        Place::Before(next) => points.blend(next, x, value),
    }
}

fn color(points: &Points<impl Fn(usize) -> f32>, x: f32, value: impl Fn(usize) -> u32) -> u32 {
    if points.count == 0 {
        return 0;
    }
    match points.place(x) {
        Place::On(i) => value(i),
        Place::Before(next) => SHIFTS.iter().fold(0, |out, &shift| {
            let c = points.blend(next, x, |i| channel(value(i), shift));
            out | u32::from((c * 255.0).round_ties_even() as i32 as u8) << shift
        }),
    }
}

/// A channel an argument gave: clamped to 0..1, then rounded half up to a byte.
fn pack(channels: [f32; 4]) -> u32 {
    SHIFTS.iter().zip(channels).fold(0, |out, (&shift, c)| {
        out | (((c.clamp(0.0, 1.0) * 255.0 + 0.5) as u32) << shift)
    })
}

fn number(points: &Table, i: usize) -> f64 {
    points.get_int(i as i32 + 1).as_num().unwrap_or(0.0)
}

/// `(kind, xs, values, x)`: the points in two lists, and where to read the curve.
fn read(
    vm: &mut Vm,
    nargs: usize,
    evaluate: impl Fn(&Points<&dyn Fn(usize) -> f32>, &Table, f32) -> f64,
) -> Result<usize, LuaError> {
    let kind = vm.check_number(nargs, 1)? as u8;
    let (xs, values) = (vm.check_table(nargs, 2)?, vm.check_table(nargs, 3)?);
    let x = vm.check_number(nargs, 4)? as f32;
    let (xs, values) = (vm.heap.table(xs), vm.heap.table(values));
    let at = |i: usize| number(xs, i) as f32;
    let points = Points {
        count: xs.length(),
        kind,
        at: &at as &dyn Fn(usize) -> f32,
    };
    let out = evaluate(&points, values, x);
    Ok(vm.ret1(Value::Num(out)))
}

/// The chunk's side of it: `single(x)`, `packColor(r, g, b, a)`, `unpackColor(color)`,
/// `curveNumber` and `curveColor(kind, xs, values, x)`.
pub(super) fn install(lua: &Lua, shared: &mlua::Table) -> mlua::Result<()> {
    shared.set(
        "single",
        lua.create_native("single", |vm, nargs| {
            let x = vm.check_number(nargs, 1)? as f32;
            Ok(vm.ret1(Value::Num(f64::from(x))))
        })?,
    )?;
    shared.set(
        "packColor",
        lua.create_native("packColor", |vm, nargs| {
            let mut channels = [0.0; 4];
            for (i, c) in channels.iter_mut().enumerate() {
                *c = vm.check_number(nargs, i + 1)? as f32;
            }
            Ok(vm.ret1(Value::Num(f64::from(pack(channels)))))
        })?,
    )?;
    shared.set(
        "unpackColor",
        lua.create_native("unpackColor", |vm, nargs| {
            let color = vm.check_number(nargs, 1)? as u32;
            for shift in SHIFTS {
                vm.push(Value::Num(f64::from(channel(color, shift))));
            }
            Ok(4)
        })?,
    )?;
    shared.set(
        "curveNumber",
        lua.create_native("Evaluate", |vm, nargs| {
            read(vm, nargs, |points, values, x| {
                f64::from(scalar(points, x, |i| number(values, i) as f32))
            })
        })?,
    )?;
    shared.set(
        "curveColor",
        lua.create_native("Evaluate", |vm, nargs| {
            read(vm, nargs, |points, values, x| {
                f64::from(color(points, x, |i| number(values, i) as u32))
            })
        })?,
    )
}

#[cfg(test)]
mod tests {
    use super::{color, pack, scalar, Place, Points, COSINE, CUBIC, LINEAR, STEP};

    fn at(kind: u8, points: &[(f32, f32)], x: f32) -> f32 {
        let curve = Points {
            count: points.len(),
            kind,
            at: |i: usize| points[i].0,
        };
        scalar(&curve, x, |i| points[i].1)
    }

    #[test]
    fn a_curve_holds_its_ends_and_blends_between_its_points() {
        let points = [(0.0, 0.0), (5.0, 0.25), (10.0, 1.0)];
        for (kind, x, want) in [
            (LINEAR, -4.0, 0.0),
            (LINEAR, 2.5, 0.125),
            (LINEAR, 7.5, 0.625),
            (LINEAR, 99.0, 1.0),
            (STEP, 4.9, 0.0),
            (STEP, 5.0, 0.25),
            (STEP, 9.9, 0.25),
            (STEP, 10.0, 1.0),
            (COSINE, 2.5, 0.125),
            (COSINE, 7.5, 0.625),
            // Below four points a cubic eases as the cosine does.
            (CUBIC, 7.5, 0.625),
        ] {
            let got = at(kind, &points, x);
            assert!(
                (got - want).abs() < 1e-6,
                "{kind} at {x}: {got}, not {want}"
            );
        }
        // A quarter into a segment the cosine lags behind the line.
        assert!(at(COSINE, &points, 1.25) < at(LINEAR, &points, 1.25));
        assert_eq!(at(LINEAR, &[], 3.0), 0.0);
        assert_eq!(at(CUBIC, &[(4.0, 7.0)], 3.0), 7.0);
    }

    #[test]
    fn a_cubic_runs_between_its_inner_points() {
        let line: Vec<(f32, f32)> = (-1..=3).map(|x| (x as f32, 2.0 * x as f32)).collect();
        assert_eq!(at(CUBIC, &line, 0.5), 1.0);
        assert_eq!(at(CUBIC, &line, -1.0), 0.0);
        assert_eq!(at(CUBIC, &line, 9.0), 4.0);
        // Steered by the end points alone it overshoots between two equal ones.
        let bump = [(0.0, 0.0), (1.0, 1.0), (2.0, 1.0), (3.0, 0.0)];
        assert_eq!(at(CUBIC, &bump, 1.5), 1.125);
    }

    #[test]
    fn a_point_of_the_same_x_ends_the_segment_before_it() {
        let points = [(0.0, 0.0), (1.0, 1.0), (1.0, 5.0), (2.0, 6.0)];
        let curve = Points {
            count: 4,
            kind: LINEAR,
            at: |i: usize| points[i].0,
        };
        assert_eq!(curve.place(1.0), Place::Before(3));
        assert_eq!(at(LINEAR, &points, 1.0), 5.0);
        assert_eq!(at(STEP, &points, 1.0), 5.0);
    }

    #[test]
    fn a_colour_packs_to_the_nearest_even_byte_and_wraps() {
        let (red, clear) = (pack([1.0, 0.0, 0.0, 1.0]), pack([-3.0, 0.0, 0.0, 0.0]));
        assert_eq!((red, clear), (0xffff_0000, 0));
        assert_eq!(pack([0.5, 0.25, 2.0, 0.0]), 0x0080_40ff);
        let between = |kind: u8, colors: &[u32], x: f32| {
            let curve = Points {
                count: colors.len(),
                kind,
                at: |i: usize| i as f32,
            };
            color(&curve, x, |i| colors[i])
        };
        assert_eq!(between(LINEAR, &[clear, red], 0.5), 0x8080_0000);
        assert_eq!(between(STEP, &[clear, red], 0.5), clear);
        assert_eq!(between(LINEAR, &[], 0.5), 0);
        // 1.125 of a full channel is 286.9: the byte 31.
        assert_eq!(between(CUBIC, &[clear, red, red, clear], 1.5), 0x1f1f_0000);
    }
}
