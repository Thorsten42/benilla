//! tortoise: the light of a fire whose model carries none. Most of the game's braziers, torches,
//! candles and campfires are flames alone (135 of 153 such models in Thorsten's install); under
//! `lampLight` each of them is a lamp of its flame's colour, beside the lights that models and
//! buildings bring themselves ([`super::lamps`]). A [`Flame`] draws nothing and the reference's
//! light pack never reads one, so with the setting at 0 the picture is the reference's.

use benilla_assets::coords::wow_to_bevy;
use benilla_assets::{ModelAnimations, ModelEmitter, ModelLight};
use benilla_formats::ParticleBlend;
use bevy::prelude::*;

use super::lamps::Lamp;

/// A burning model's flame, at its entity's place.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct Flame {
    /// The flame's hue, its strongest channel 1.
    pub colour: [f32; 3],
    /// The flame's half-extent at its widest, yards of the model: a candle's is a few hundredths.
    pub size: f32,
}

/// The states a flame burns in, for a model that has others: a brazier that its quest lights
/// keeps its flame's gate shut while it stands closed.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct FlameGate {
    /// Whose running animation tells the state.
    host: Entity,
    /// The slot of a model that plays nothing.
    idle: usize,
    /// Whether the flame burns, slot by slot.
    burns: Vec<bool>,
}

impl FlameGate {
    /// The gate of a model's flame; `None` for one that burns in every state.
    pub fn of(emitters: &[ModelEmitter], host: Entity) -> Option<Self> {
        let burning = || emitters.iter().filter(|e| burning(&e.def).is_some());
        let slots = burning().map(|e| e.def.timing.slots()).max()?;
        let burns: Vec<bool> = (0..slots)
            .map(|s| burning().any(|e| e.def.timing.opens(Some(s))))
            .collect();
        burns.contains(&false).then(|| Self {
            host,
            idle: burning().next().map_or(0, |e| e.idle_seq),
            burns,
        })
    }

    /// Whether the flame burns in slot `playing`, or in the one the model idles in.
    fn lit(&self, playing: Option<usize>) -> bool {
        self.burns.get(playing.unwrap_or(self.idle)).copied() != Some(false)
    }

    /// Whether the flame of a model that stands as it was placed burns.
    pub fn lit_idle(&self) -> bool {
        self.lit(None)
    }

    /// Whether the flame burns now.
    pub(super) fn open(&self, hosts: &Query<(&AnimationPlayer, &ModelAnimations)>) -> bool {
        let playing = hosts.get(self.host).ok();
        self.lit(
            playing
                .and_then(|(player, anims)| crate::doodad_anim::playing_seq(player, anims))
                .map(|(slot, _)| slot),
        )
    }
}

/// The half-extent from which on a flame is a fire and lights as far as one.
const FIRE_SIZE: f32 = 0.45;
/// The yards a fire of that size lights, and a candle's least.
const FIRE_END: f32 = 13.0;
const LEAST_END: f32 = 4.0;
/// How much of its colour a fire adds, as a building's own light does.
const FIRE_STRENGTH: f32 = 0.8;
/// A flame this near a light that a model or building brings is that light's own flame.
const LIT_ALREADY: f32 = 4.5;
/// Two flames this near are one fire.
const ONE_FIRE: f32 = 1.5;

/// The hue of a flame texture by its file name, `None` for a texture that shows no flame. The
/// game's flames come in one set per colour (`FlameLickSmall`, `FlameLickSmallBlue` ..).
fn hue(texture: &str) -> Option<[f32; 3]> {
    let name = texture.rsplit(['\\', '/']).next()?.to_ascii_lowercase();
    let flame = ["flame", "fire", "lavalump"]
        .iter()
        .any(|w| name.starts_with(w));
    if !flame || name.starts_with("firecracker") {
        return None;
    }
    let has = |w: &str| name.contains(w);
    Some(if has("blue") {
        [0.38, 0.62, 1.0]
    } else if has("green") {
        [0.42, 1.0, 0.36]
    } else if has("purple") {
        [0.72, 0.4, 1.0]
    } else if has("white") {
        [1.0; 3]
    } else {
        [1.0, 0.64, 0.27]
    })
}

/// The flame of a model that burns and brings no light of its own: where it stands in the model
/// (Bevy axes, its flames' mean), and what it is. `None` for a model with a casting light.
pub fn flame_of(emitters: &[ModelEmitter], lights: &[ModelLight]) -> Option<(Vec3, Flame)> {
    if lights.iter().any(|l| l.def.casts()) {
        return None;
    }
    flame(emitters.iter().map(|e| &e.def))
}

/// The hue and the half-extent of an emitter that is a flame.
fn burning(def: &benilla_formats::ParticleEmitterDef) -> Option<([f32; 3], f32)> {
    let hue = def.texture.as_deref().and_then(hue)?;
    if def.blend != ParticleBlend::Add || def.timing.peak_rate() <= 0.0 {
        return None;
    }
    let size = def.over_life.scale.iter().fold(0.0f32, |m, s| m.max(*s));
    (size > 0.0).then_some((hue, size))
}

fn flame<'a>(
    defs: impl Iterator<Item = &'a benilla_formats::ParticleEmitterDef>,
) -> Option<(Vec3, Flame)> {
    let mut at = Vec3::ZERO;
    let mut n = 0.0f32;
    let mut widest: Option<Flame> = None;
    for def in defs {
        let Some((hue, size)) = burning(def) else {
            continue;
        };
        at += wow_to_bevy(def.position);
        n += 1.0;
        if widest.is_none_or(|w| size > w.size) {
            // The particle's own colour tints the picture, as a white flame's always does.
            let [r, g, b, _] = def.over_life.color[1];
            let tinted = [hue[0] * r, hue[1] * g, hue[2] * b];
            let most = tinted.iter().fold(0.0f32, |m, c| m.max(*c));
            let colour = if most > 0.05 {
                tinted.map(|c| c / most)
            } else {
                hue
            };
            widest = Some(Flame { colour, size });
        }
    }
    widest.map(|flame| (at / n, flame))
}

/// The lamps of the `flames` round an eye (each with its place and its model's scale), without
/// those that stand by one of the `lit` places, and one for flames that burn as one.
pub(super) fn flame_lamps(
    flames: impl Iterator<Item = (Vec3, f32, Flame)>,
    lit: &[Vec3],
    out: &mut Vec<Lamp>,
) {
    let from = out.len();
    for (at, scale, flame) in flames {
        let near = |a: Vec3, reach: f32| a.distance_squared(at) < reach * reach;
        if lit.iter().any(|l| near(*l, LIT_ALREADY))
            || out[from..].iter().any(|l| near(l.at, ONE_FIRE))
        {
            continue;
        }
        let share = (flame.size * scale / FIRE_SIZE).clamp(0.0, 1.0).sqrt();
        out.push(Lamp {
            at,
            colour: flame.colour,
            start: 0.0,
            end: LEAST_END + (FIRE_END - LEAST_END) * share,
            strength: FIRE_STRENGTH * (0.4 + 0.6 * share),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flame_picture_tells_its_hue_and_nothing_else_burns() {
        let warm = hue("Spells\\FlameLickSmall.blp").unwrap();
        assert!(warm[0] > warm[1] && warm[1] > warm[2]);
        let blue = hue("WORLD/GENERIC/FlameLickSmallMagicBlue.blp").unwrap();
        assert!(blue[2] > blue[0]);
        assert!(hue("Spells\\Fire10020Blue.blp").unwrap()[2] == 1.0);
        for not in [
            "FireCracker.blp",
            "ToonSmoke16.blp",
            "GlowBall.blp",
            "CyanStarFlash.blp",
        ] {
            assert!(hue(not).is_none(), "{not}");
        }
    }

    /// A brazier that stands unlit until its quest lights it: closed in slot 0, open in slot 1.
    #[test]
    fn a_gated_flame_follows_its_models_state() {
        let gate = FlameGate {
            host: Entity::PLACEHOLDER,
            idle: 0,
            burns: vec![false, true],
        };
        assert!(!gate.lit_idle() && !gate.lit(Some(0)) && gate.lit(Some(1)));
        // A slot the model does not have hides no fire.
        assert!(gate.lit(Some(7)));
        assert_eq!(FlameGate::of(&[], Entity::PLACEHOLDER), None);
    }

    /// A light beside its own flame stays the one light there; flames that stand together are one.
    #[test]
    fn a_fire_is_one_lamp_and_none_where_a_light_burns() {
        let fire = Flame {
            colour: [1.0, 0.6, 0.3],
            size: 0.6,
        };
        let candle = Flame { size: 0.03, ..fire };
        let flames = [
            (Vec3::ZERO, 1.0, fire),
            (Vec3::X, 1.0, fire),
            (Vec3::X * 20.0, 1.0, fire),
            (Vec3::X * 40.0, 1.0, candle),
        ];
        let mut out = Vec::new();
        flame_lamps(flames.into_iter(), &[Vec3::X * 23.0], &mut out);
        assert_eq!(
            out.len(),
            2,
            "one for the pair, none by the light, the candle"
        );
        assert_eq!(out[0].end, FIRE_END);
        assert!(out[1].end < 0.6 * FIRE_END && out[1].strength < out[0].strength);
    }
}
