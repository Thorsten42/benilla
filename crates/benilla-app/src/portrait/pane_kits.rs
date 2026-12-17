//! ClassicAPI's `PlayerModel:ApplySpellVisualKit` in the pane booths: each kit's effect models hang
//! at the copy's attachments, one per effect column, and play their sequence on their own; the
//! kit's tint lands on the copy's rig slot and its alpha in the copy's build
//! ([`super::Built::alpha`]). A pane's kits go with its model
//! ([`benilla_ui::widget::CharacterPane::apply_kit`]); a copy the booth rebuilds under them (a
//! re-dress, a new light) has them hung again.
//!
//! Follows ClassicAPI's `model/VisualKit.cpp`.

use std::collections::{HashMap, HashSet};

use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;

use benilla_assets::M2Model;
use benilla_formats::{SpellVisualCatalog, WORLD_EFFECT_TAG};
use benilla_ui::widget::{FrameHandle, PaneArm, PaneKit, ANIM_STAND};

use super::super::booth::{BoothInstance, BoothMotion};
use super::super::Booths;
use super::scenes::{spawn_file_model, FileKit, SceneFiles};
use super::{step_copy, Hold, PaneBooths, Turn};
use crate::ui_models::PaneLights;

/// `ANIM_HOLD`: the pose a lasting effect keeps once its sequence ends, when its model has one.
const ANIM_HOLD: u16 = 158;

/// The tint and alpha `kits` set on the copy: each kit's procedures in apply order, so a later
/// kit's value replaces an earlier one's (`ApplyProcedures`: kind 1 the tint, kind 14 the alpha).
pub(super) fn kit_procs(
    visuals: &SpellVisualCatalog,
    kits: &[PaneKit],
) -> (Option<[u8; 3]>, Option<f32>) {
    let (mut tint, mut alpha) = (None, None);
    for kit in kits {
        let Some(row) = visuals.kit(kit.id) else {
            continue;
        };
        for node in row.char_procs().filter_map(crate::aura_visual::node_for) {
            match node {
                crate::aura_visual::AuraNode::Tint(rgb) => tint = Some(rgb),
                crate::aura_visual::AuraNode::Alpha(a) => alpha = Some(a.clamp(0.0, 1.0)),
                // The ghost routine applies these two alone.
                crate::aura_visual::AuraNode::AnimRate(_) => {}
            }
        }
    }
    (tint, alpha)
}

/// Every pane's hung kit effects, for one VM.
#[derive(Resource, Default)]
pub(crate) struct PaneKits {
    session: u64,
    panes: HashMap<FrameHandle, PaneKitState>,
}

#[derive(Default)]
struct PaneKitState {
    /// The copy the effects hang on ([`super::Built::copy`]).
    copy: u64,
    effects: Vec<KitEffect>,
    /// The one-shot effects whose sequence ended, by kit serial and attachment: a copy rebuilt
    /// under them does not play them again.
    done: HashSet<(u64, u16)>,
    /// The rig slot this pane's kits tinted.
    tinted: Option<u16>,
}

/// One effect column of one kit: `Hang`'s model at its attachment.
struct KitEffect {
    /// The kit's serial and the column's attachment.
    key: (u64, u16),
    one_shot: bool,
    file: Handle<M2Model>,
    /// The seat under the copy's attachment anchor and the effect's model root under it.
    hung: Option<(Entity, Entity)>,
    /// The model was built onto its root.
    built: bool,
    chain: Option<EffectChain>,
}

/// An effect model's own sequence: Stand from its creation, then at each clean end the one-shot
/// stops (`OnEffectDone`), and a lasting one holds Hold when its model has it, else plays the
/// ended animation again (`OnEffectLoop`).
struct EffectChain {
    turn: Turn,
    serial: u64,
    anim: u16,
}

impl EffectChain {
    /// The chain of a model as its spawn leaves it, on the Stand its load armed.
    fn armed(
        anims: &benilla_assets::ModelAnimations,
        catalog: &benilla_formats::AnimDataCatalog,
    ) -> Self {
        let stand = anims.resolve(ANIM_STAND, catalog).id;
        EffectChain {
            turn: Turn {
                playing: anims.find(stand).map(|c| c.node),
                ..Turn::default()
            },
            serial: 0,
            anim: ANIM_STAND,
        }
    }

    fn arm(&self) -> PaneArm {
        PaneArm {
            anim_id: self.anim,
            serial: self.serial,
            blend: true,
            offset_ms: 0,
        }
    }
}

/// The render resources an effect's build spends.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct KitRender<'w> {
    mats: benilla_world::model_render::M2BatchMaterials<'w>,
    palettes: ResMut<'w, benilla_world::rig_palette::RigPalettes>,
    lights: PaneLights<'w>,
    anim_data: Option<Res<'w, crate::creature_anim::AnimData>>,
    rng: ResMut<'w, benilla_assets::AnimRng>,
    time: Res<'w, Time<bevy::time::Real>>,
    visuals: Option<Res<'w, crate::creature_anim::SpellVisuals>>,
    tints: ResMut<'w, benilla_world::instance_tint::InstanceTints>,
    tint_mirrors: ResMut<'w, benilla_world::instance_tint::InstanceTintMirrors>,
}

/// Take an effect off its copy: its seat and model, and their emitters' particles drained.
///
/// Deviation: a lasting effect dropped with its model drains the particles already out; the
/// DLL's model destructor frees them at once.
fn unhang(commands: &mut Commands, effect: &mut KitEffect) {
    if let Some((seat, _)) = effect.hung.take() {
        commands.entity(seat).try_despawn();
    }
    effect.built = false;
    effect.chain = None;
}

/// The per-frame pass over the panes' kits, after the panes' sync built this frame's copies.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_pane_kits(
    mut commands: Commands,
    feed: Res<crate::ui_panes::CharacterPanes>,
    mut kits: ResMut<PaneKits>,
    panes: Res<PaneBooths>,
    mut booths: ResMut<Booths>,
    mut files: SceneFiles,
    mut render: KitRender,
    mut poses: Query<&mut benilla_world::rig_anim::RigPose>,
    mut rigs: Query<(&mut AnimationPlayer, &benilla_assets::ModelAnimations)>,
    skins: Query<&benilla_world::rig_palette::RigSkin>,
) {
    let kits = &mut *kits;
    if kits.session != feed.session {
        kits.session = feed.session;
        kits.panes.clear();
    }
    // A pane gone from the list took its booth, and its effects with it.
    kits.panes.retain(|h, st| {
        let keep = feed.rows.iter().any(|p| p.handle == *h);
        if !keep {
            for effect in &mut st.effects {
                unhang(&mut commands, effect);
            }
        }
        keep
    });
    let Some(visuals) = render.visuals.as_deref().map(|v| &v.0) else {
        return;
    };
    let now = render.time.elapsed_secs_f64();
    for pane in &feed.rows {
        if pane.kits.is_empty() && !kits.panes.contains_key(&pane.handle) {
            continue;
        }
        let st = kits.panes.entry(pane.handle).or_default();
        // The copy the effects hang on, drawn this frame.
        let host = panes
            .panes
            .get(&pane.handle)
            .filter(|_| panes.drawn.contains(&pane.handle))
            .and_then(|b| Some((b, b.built.as_ref()?)));
        let Some((booth_pane, built)) = host else {
            continue;
        };
        let Some(booth) = booths.0.get_mut(&booth_pane.key) else {
            continue;
        };
        let root = booth.root;
        // A copy built under the effects took them down with its old rig. Its own rig lands with
        // this frame's commands, and an anchor asked of the old one now would outlive it, so the
        // effects hang from the next frame.
        if st.copy != built.copy {
            st.copy = built.copy;
            for effect in &mut st.effects {
                unhang(&mut commands, effect);
            }
            continue;
        }

        // The effects the kits name: each column with a file, at an attachment the copy has
        // (`Hang`: a model without it hangs nothing). The world column is the world's alone.
        let mut wanted: Vec<((u64, u16), bool, &str)> = Vec::new();
        for kit in &pane.kits {
            let Some(row) = visuals.kit(kit.id) else {
                continue;
            };
            for (tag, effect_id) in row.effects() {
                if tag == WORLD_EFFECT_TAG
                    || st.done.contains(&(kit.serial, tag))
                    || !built.points.iter().any(|p| p.id == tag)
                {
                    continue;
                }
                if let Some(path) = visuals.effect_path(effect_id) {
                    wanted.push(((kit.serial, tag), kit.one_shot, path));
                }
            }
        }
        st.done
            .retain(|(serial, _)| pane.kits.iter().any(|k| k.serial == *serial));
        st.effects.retain_mut(|effect| {
            let keep = wanted.iter().any(|(key, _, _)| *key == effect.key);
            if !keep {
                unhang(&mut commands, effect);
            }
            keep
        });
        for (key, one_shot, path) in &wanted {
            if !st.effects.iter().any(|e| e.key == *key) {
                st.effects.push(KitEffect {
                    key: *key,
                    one_shot: *one_shot,
                    file: files.load(path),
                    hung: None,
                    built: false,
                    chain: None,
                });
            }
        }

        // Hang each effect on its attachment's anchor (`M2::Attach`), then build it there.
        let layer: RenderLayers = booth.layer.clone();
        let mut ended: Vec<(u64, u16)> = Vec::new();
        for effect in &mut st.effects {
            if effect.hung.is_none() {
                if !files.loaded(&effect.file) {
                    continue;
                }
                let Some(point) = built.points.iter().find(|p| p.id == effect.key.1) else {
                    continue;
                };
                let Some(anchor) = poses
                    .get_mut(root)
                    .ok()
                    .and_then(|mut pose| pose.anchor_for(&mut commands, root, point.bone))
                else {
                    continue; // the copy's rig lands with the commands: next frame
                };
                let model = commands
                    .spawn((
                        Name::new(format!("pane kit {} effect {}", effect.key.0, effect.key.1)),
                        Transform::IDENTITY,
                        Visibility::Inherited,
                        layer.clone(),
                    ))
                    .id();
                let seat = commands
                    .spawn((
                        Transform::from_translation(point.offset),
                        Visibility::Inherited,
                        layer.clone(),
                        benilla_world::rig_anim::RigFrame(model),
                        ChildOf(anchor),
                    ))
                    .id();
                commands.entity(model).insert(ChildOf(seat));
                effect.hung = Some((seat, model));
                debug!(
                    "pane kit: {:?} kit {} hangs {:?} at attachment {} (bone {})",
                    booth_pane.name,
                    effect.key.0,
                    effect.file.path(),
                    effect.key.1,
                    point.bone
                );
            }
            let Some((_, model)) = effect.hung else {
                continue;
            };
            if !effect.built {
                let mut kit = FileKit {
                    mats: &mut render.mats,
                    palettes: &mut render.palettes,
                    lights: &mut render.lights,
                    anim_data: render.anim_data.as_deref().map(|a| &a.0),
                };
                // The effect takes the pane's light (`LightChild`) and its own player.
                effect.built = spawn_file_model(
                    &mut commands,
                    &mut files,
                    &mut kit,
                    booth,
                    model,
                    &effect.file,
                    built.scene,
                    BoothInstance::default(),
                    BoothMotion::Loop,
                )
                .is_some();
                continue; // its player lands with the commands
            }
            let (Ok((mut player, anims)), Some(anim_data)) =
                (rigs.get_mut(model), render.anim_data.as_deref())
            else {
                continue;
            };
            let catalog = &anim_data.0;
            let chain = effect
                .chain
                .get_or_insert_with(|| EffectChain::armed(anims, catalog));
            let arm = chain.arm();
            let rng = &mut render.rng;
            if step_copy(
                &mut player,
                anims,
                catalog,
                rng,
                &mut chain.turn,
                arm,
                now,
                Hold::default(),
            )
            .is_none()
            {
                continue;
            }
            if effect.one_shot {
                // `OnEffectDone` → `CEffect::Stop`: hidden, its emitters stop and the particles
                // out finish (`OwnerLoss::Drain`), then released.
                debug!(
                    "pane kit: {:?} kit {} one-shot at attachment {} ended",
                    booth_pane.name, effect.key.0, effect.key.1
                );
                ended.push(effect.key);
                continue;
            }
            // `OnEffectLoop`: Hold when the model has it, else the ended animation again.
            if anims.find(ANIM_HOLD).is_some() {
                chain.anim = ANIM_HOLD;
            }
            chain.serial += 1;
            let arm = chain.arm();
            step_copy(
                &mut player,
                anims,
                catalog,
                rng,
                &mut chain.turn,
                arm,
                now,
                Hold::default(),
            );
        }
        for key in ended {
            st.done.insert(key);
            if let Some(i) = st.effects.iter().position(|e| e.key == key) {
                let mut effect = st.effects.swap_remove(i);
                unhang(&mut commands, &mut effect);
            }
        }

        // The tint on the copy's rig slot (`M2::SetDiffuse`); the slot's free hook clears it
        // with the copy.
        let tint = kit_procs(visuals, &pane.kits).0;
        let slot = skins.get(root).ok().map(|s| s.slot);
        if let Some(old) = st.tinted.filter(|&o| Some(o) != slot || tint.is_none()) {
            render
                .tints
                .set(old, benilla_world::instance_tint::IDENTITY);
            st.tinted = None;
        }
        if let (Some(rgb), Some(slot)) = (tint, slot) {
            render
                .tints
                .set(slot, benilla_world::instance_tint::pack(rgb));
            st.tinted = Some(slot);
            // The pane's light buffer carries the tint region from the first pane that tints on
            // it; a copy's slot is its own, so no world unit's tint shows there.
            if let Some((key, buffer)) = render.lights.keyed_buffer(built.scene) {
                render.tint_mirrors.0.entry(key).or_insert(buffer);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use benilla_formats::{char_proc_type, CharProc, SpellVisualCatalog, VisualKit};
    use benilla_ui::widget::PaneKit;

    use super::kit_procs;

    fn kit(procs: &[(i32, f32)]) -> VisualKit {
        let mut row = VisualKit::default();
        for (slot, &(ty, value)) in row.char_proc_slots.iter_mut().zip(procs) {
            *slot = Some(CharProc {
                ty,
                params: [value, 0.0, 0.0, 0.0],
            });
        }
        row
    }

    fn applied(ids: &[u32]) -> Vec<PaneKit> {
        ids.iter()
            .enumerate()
            .map(|(i, &id)| PaneKit {
                id,
                one_shot: false,
                serial: i as u64 + 1,
            })
            .collect()
    }

    /// `ApplyProcedures` per kit in apply order: a later kit's tint or alpha replaces an earlier
    /// one's, the alpha clamped to 0..1, and a kit with no row sets nothing.
    #[test]
    fn a_later_kit_sets_the_tint_and_alpha_over_an_earlier_one() {
        let visuals = SpellVisualCatalog::from_tables(
            HashMap::new(),
            HashMap::from([
                (
                    1,
                    kit(&[
                        (char_proc_type::TINT, 0xff_0000 as f32),
                        (char_proc_type::ALPHA, 0.5),
                    ]),
                ),
                (2, kit(&[(char_proc_type::TINT, 0x00_00ff as f32)])),
                (3, kit(&[(char_proc_type::ALPHA, 2.0)])),
            ]),
        );
        assert_eq!(kit_procs(&visuals, &applied(&[])), (None, None));
        assert_eq!(
            kit_procs(&visuals, &applied(&[1, 2])),
            (Some([0, 0, 255]), Some(0.5))
        );
        assert_eq!(
            kit_procs(&visuals, &applied(&[1, 2, 3, 99])),
            (Some([0, 0, 255]), Some(1.0))
        );
    }
}
