//! ClassicAPI's spell clamping (`spellClampingEnable`, `spellClampingMinRange`): a ground spell
//! committed at the cursor (`C_Spell.CastAtCursor`) past its maximum range lands on the ground at
//! the edge of its range, found along the cursor ray's line at the caster's depth; one nearer than
//! its minimum range, but not nearer than the floor, is pushed out to just past it. The DLL runs it
//! only in `CommitAtCursor`, so a placement by hand is never clamped. Follows ClassicAPI's
//! `spell/Placement.cpp`.

use benilla_assets::coords::{bevy_to_wow, wow_to_bevy};
use benilla_ui::script::UiScript;
use benilla_world::collision::WorldCollision;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

/// The vertical trace's reach below a sample (`GroundBelow`'s 50 yards).
const GROUND_REACH: f32 = 50.0;
/// The step back when a sample finds no ground or ground still out of range.
const STEP_BACK: f32 = 1.0;
/// The step forward once ground within range is found.
const STEP_FORWARD: f32 = 0.05;
/// The samples the walk takes at most.
const MAX_STEPS: usize = 15;
/// The height above the hit the pushed point's trace starts from.
const PUSH_RISE: f32 = 25.0;
/// The minimum range's floor when `spellClampingMinRange` is 0 (3.80.2's default).
const MIN_RANGE_FLOOR: f32 = 1.75;

/// What the clamp reads: the world's trace, the caster's feet and the spell's range.
#[derive(SystemParam)]
pub(crate) struct GroundClamp<'w, 's> {
    collision: WorldCollision<'w, 's>,
    me: Query<'w, 's, &'static Transform, With<crate::net::SelfPlayer>>,
    spells: Option<Res<'w, crate::ui_action::Spells>>,
    mods: Option<Res<'w, crate::spell::SpellModifiers>>,
    units: crate::spell::RangeUnits<'w, 's>,
}

impl GroundClamp<'_, '_> {
    /// `point` (wire coordinates) clamped for `spell_id` as `ClampToRange` does, or as given when
    /// the switch is off or a part is missing.
    pub(crate) fn clamp(&self, script: &UiScript, spell_id: u32, point: [f32; 3]) -> [f32; 3] {
        let cvar = |name: &str| {
            script
                .cvar(name)
                .and_then(|v| v.trim().trim_end_matches('f').parse::<f32>().ok())
        };
        if cvar("spellClampingEnable").is_none_or(|v| v == 0.0) {
            return point;
        }
        let Some(near) = benilla_ui::script::pfui_host::macro_verbs::cursor_ray_near(script.lua())
        else {
            return point;
        };
        let Ok(feet) = self.me.single() else {
            return point;
        };
        let Some((min, max)) = self.range(spell_id) else {
            return point;
        };
        let floor = cvar("spellClampingMinRange").unwrap_or(0.0);
        let floor = if floor == 0.0 { MIN_RANGE_FLOOR } else { floor };
        let clamped = clamp_to_range(
            wow_to_bevy(near),
            wow_to_bevy(point),
            feet.translation,
            min,
            max,
            floor,
            |p| self.ground_below(p),
        );
        debug!(
            "spell clamp: {spell_id} at {:.2} yd -> {:.2} yd (range {min:.2}..{max:.2})",
            wow_to_bevy(point).distance(feet.translation),
            clamped.distance(feet.translation),
        );
        bevy_to_wow(clamped)
    }

    /// The spell's minimum and maximum range for the caster, no unit target (`CasterMinMax`).
    fn range(&self, spell_id: u32) -> Option<(f32, f32)> {
        let spells = self.spells.as_deref()?;
        let d = spells.catalog.get(spell_id)?;
        let row = spells.ranges.get(d.range_index);
        let targets = benilla_formats::RangeTargets {
            target: None,
            attack_target: None,
        };
        self.mods
            .as_deref()?
            .min_max_range(d, row, self.units.caster(), targets)
            .filter(|&(_, max)| max > 0.0)
    }

    /// `GroundBelow`: the world under `p`, traced 50 yards straight down.
    fn ground_below(&self, p: Vec3) -> Option<Vec3> {
        self.collision
            .ray_body(p, Dir3::NEG_Y, GROUND_REACH)
            .map(|hit| p - Vec3::Y * hit.distance)
    }
}

/// `ClampToRange` in Bevy space: `near` is the cursor ray's near point, `point` its hit, `caster`
/// the caster's feet, `ground` the vertical trace.
pub(crate) fn clamp_to_range(
    near: Vec3,
    point: Vec3,
    caster: Vec3,
    min: f32,
    max: f32,
    floor: f32,
    ground: impl Fn(Vec3) -> Option<Vec3>,
) -> Vec3 {
    let dist = point.distance(caster);
    if dist > max {
        // Q: the camera ray at the caster's depth, its plane square to the ray.
        let ray = point - near;
        let len2 = ray.length_squared();
        if len2 <= 0.0 {
            return point;
        }
        let q = near + ray * ((caster - near).dot(ray) / len2);
        let Some(u) = (point - q).try_normalize() else {
            return point;
        };
        let ground_at = |s: f32| ground(q + u * s);
        let mut s = max - 0.001;
        let mut step = 0;
        while step < MAX_STEPS && s > 0.0 {
            let Some(found) = ground_at(s) else {
                s -= STEP_BACK;
                step += 1;
                continue;
            };
            let d = found.distance(caster);
            if d > max - 0.001 {
                s -= STEP_BACK;
                step += 1;
                continue;
            }
            if d < min + 0.001 {
                return point;
            }
            let mut at = found;
            step += 1;
            while step < MAX_STEPS && max - at.distance(caster) > 0.1 {
                let Some(next) = ground_at(s + STEP_FORWARD) else {
                    break;
                };
                if next.distance(caster) > max - 0.001 {
                    break;
                }
                s += STEP_FORWARD;
                at = next;
                step += 1;
            }
            return at;
        }
        return point;
    }
    if min > 0.0 && dist < min && dist >= floor {
        // Out along the caster-to-hit line, level, to just past the minimum range, onto the
        // ground below a point 25 yards above the hit's height; no ground keeps the hit.
        let flat = Vec3::new(point.x - caster.x, 0.0, point.z - caster.z);
        if let Some(dir) = flat.try_normalize() {
            let out = caster + dir * (min + 0.001);
            if let Some(found) = ground(Vec3::new(out.x, point.y + PUSH_RISE, out.z)) {
                return found;
            }
        }
    }
    point
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Flat ground at y 0 everywhere.
    fn flat(p: Vec3) -> Option<Vec3> {
        Some(Vec3::new(p.x, 0.0, p.z))
    }

    #[test]
    fn a_point_past_the_range_lands_on_the_ground_at_its_edge() {
        let caster = Vec3::ZERO;
        let near = Vec3::new(0.0, 10.0, 10.0);
        let point = Vec3::new(0.0, 0.0, -60.0);
        let at = clamp_to_range(near, point, caster, 0.0, 30.0, 1.75, flat);
        let d = at.distance(caster);
        assert!(d <= 30.0 && d > 29.8, "{at:?} at {d}");
        assert!(at.z < 0.0 && at.y == 0.0, "{at:?}");
    }

    #[test]
    fn a_point_within_range_is_left_alone() {
        let point = Vec3::new(3.0, 0.0, -20.0);
        let at = clamp_to_range(Vec3::Y * 10.0, point, Vec3::ZERO, 0.0, 30.0, 1.75, flat);
        assert_eq!(at, point);
    }

    #[test]
    fn no_ground_keeps_the_point() {
        let point = Vec3::new(0.0, 0.0, -60.0);
        let at = clamp_to_range(Vec3::Y * 10.0, point, Vec3::ZERO, 0.0, 30.0, 1.75, |_| None);
        assert_eq!(at, point);
    }

    #[test]
    fn a_point_inside_the_minimum_is_pushed_out_but_not_below_the_floor() {
        let caster = Vec3::ZERO;
        let at = clamp_to_range(
            Vec3::Y * 10.0,
            Vec3::new(0.0, 0.5, -4.0),
            caster,
            8.0,
            30.0,
            1.75,
            flat,
        );
        assert!(
            (Vec3::new(at.x, 0.0, at.z).length() - 8.001).abs() < 1e-3,
            "{at:?}"
        );
        assert_eq!(at.y, 0.0);
        let close = Vec3::new(0.0, 0.0, -1.0);
        assert_eq!(
            clamp_to_range(Vec3::Y * 10.0, close, caster, 8.0, 30.0, 1.75, flat),
            close
        );
    }
}
