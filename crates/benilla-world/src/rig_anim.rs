//! The rig machinery the renderer needs: pose storage, the pose post-pass window, the rig world
//! composition and the free-running global-sequence channels. Which clip a unit plays and when a
//! rig parks are the game's policy (`creature_anim`); [`AnimParked`] lives here because it gates
//! the pose evaluator and the billboard joint pass.

use bevy::prelude::*;

mod compose;
mod global_seq;
mod pose;

pub(crate) use compose::seed_rig_rows;
pub use compose::{finalize_rig_worlds, PosePost, RigModelPass};
pub use global_seq::GlobalSeqDrive;
pub use pose::{RigAnchor, RigFrame, RigPose};

/// A scene's own clock in seconds, on each model root that stands in a scene that keeps one: a
/// `<Model>` widget's private `CM2Scene` (`CSimpleModel+0x314`, `0x76cfc0`), zeroed by its
/// constructor (`0x706ff0`) and advanced only by the widget's `OnUpdate` (`0x76d7f0`), which the
/// visible-frame pump calls, so a hidden pane's scene stands still. A model with none runs on the
/// world's clock. Read by the global-sequence channels ([`GlobalSeqDrive`]) and the material lanes
/// (`doodad_anim`), each against its own anchor: `clock − attach` for a global sequence
/// (`CM2Model+0x68`), `clock − lo` for a sequence band (`0x714530`).
#[derive(Component, Clone, Copy, Debug, Default, PartialEq)]
pub struct SceneClock(pub f64);

/// Parks this rig's per-bone pose evaluation: the evaluator and the pose post-passes skip it,
/// while the sequence clocks, the driver state machine and the event scanner keep running.
#[derive(Component)]
pub struct AnimParked;

/// Where Bevy's animation players advance and pose their targets, in `PostUpdate` ahead of the
/// transforms ([`animate_in_post_update`]). Every system that seats, seeks, gates or reads a
/// player around that orders on this set.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AnimationSystems;

/// Runs Bevy's animation in `PostUpdate`, in [`AnimationSystems`]. Bevy advances its players in
/// `PreUpdate` and poses their targets in the `AnimationApply` schedule ahead of `PostUpdate`.
/// This client seats and seeks its players in `Update`, gates them in `PostUpdate`, and reads them
/// back the next `Update`; on Bevy's own placement a player seated in `Update` would be posed a
/// frame before its first advance and a gated one advanced before its gate. So those steps are
/// switched off where Bevy put them and run here. `AnimationApply` keeps the step that threads the
/// changed graphs; the untargeted animation events go with the rest, as no clip here has any.
fn animate_in_post_update(app: &mut App) {
    use bevy::animation::transition::{advance_transitions, expire_completed_transitions};
    use bevy::animation::{
        advance_animations, animate_targets, AnimationAdvanceSystems, AnimationApply,
        AnimationApplySystems, AnimationPlugin,
    };

    // A headless app without Bevy's animation has nothing to move.
    if !app.is_plugin_added::<AnimationPlugin>() {
        return;
    }
    app.configure_sets(PreUpdate, AnimationAdvanceSystems.run_if(|| false))
        .configure_sets(
            AnimationApply,
            (
                AnimationApplySystems::Apply.run_if(|| false),
                AnimationApplySystems::Cleanup.run_if(|| false),
            ),
        )
        .add_systems(
            PostUpdate,
            (
                // What runs ahead of the animation may place or swap a mesh (the doodads' gate), and
                // bevy looks for changed meshes from its asset events on.
                advance_transitions.before(bevy::asset::AssetEventSystems),
                advance_animations,
                // Its access is every component a curve may write, so it pairs with everything.
                animate_targets.ambiguous_with_all(),
                expire_completed_transitions,
            )
                .chain()
                .in_set(AnimationSystems)
                .before(bevy::transform::TransformSystems::Propagate),
        );
}

/// Registers the rig machinery; `WorldPlugins` adds it, so a program with no game still poses its
/// rigs.
pub fn plugin(app: &mut App) {
    animate_in_post_update(app);
    global_seq::plugin(app);
    pose::plugin(app);
    compose::plugin(app);
}
