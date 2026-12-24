//! The spell focuses in casting range: what turns a recipe's "Requires: Anvil" red in
//! `GetTradeSkillTools` and `GetCraftSpellFocus`, whose focus flag the reference pushes as a
//! constant.
//!
//! "In range" is the server's rule, as it decides the cast: a streamed game object of type
//! SPELL_FOCUS whose focus id matches, at a 3D distance below its radius plus the player's
//! bounding radius plus the server's fixed game object size.
//!
//! Follows ClassicAPI's `tradeskill/Tools.cpp`.

use std::sync::Mutex;

use bevy::prelude::*;

use benilla_assets::LockRecover;
use benilla_protocol::EntityKind;

use crate::net::{NetEntity, ObjectStore, SelfPlayer};
use crate::ui_tradeskill::SpellFocus;

/// `GAMEOBJECT_TYPE_SPELL_FOCUS`.
const TYPE_SPELL_FOCUS: i32 = 8;
/// The server's bounding radius of every game object (`DEFAULT_WORLD_OBJECT_SIZE`).
const GAME_OBJECT_RADIUS: f32 = 0.389;

/// The focus ids in range as the feed last found them; `None` until it has run, which reads met
/// as the reference's constant does.
#[derive(Default)]
pub(crate) struct Reach(Mutex<Option<Vec<u32>>>);

impl Reach {
    pub(crate) fn met(&self, id: u32) -> bool {
        self.0
            .lock_recover()
            .as_ref()
            .is_none_or(|ids| ids.contains(&id))
    }

    #[cfg(test)]
    pub(crate) fn set(&self, ids: Vec<u32>) {
        *self.0.lock_recover() = Some(ids);
    }
}

/// Deviation: the range is measured once a frame where the DLL measures inside the call, because
/// the recipe builds read the app's state as it stands and hold no world query.
#[allow(clippy::type_complexity)] // a Bevy system's inputs
fn feed(
    focus: Option<Res<SpellFocus>>,
    templates: Option<Res<crate::go_templates::GameObjectTemplates>>,
    me: Query<(&Transform, &ObjectStore), With<SelfPlayer>>,
    objects: Query<(&Transform, &ObjectStore, &NetEntity), Without<SelfPlayer>>,
    mut found: Local<Vec<u32>>,
) {
    let Some(focus) = focus else { return };
    found.clear();
    if let (Ok((at, body)), Some(templates)) = (me.single(), templates.as_deref()) {
        let player_radius = body.0.unit_bounding_radius();
        for (tf, store, net) in &objects {
            if net.kind != EntityKind::GameObject
                || store.0.gameobject_type_id() != TYPE_SPELL_FOCUS
            {
                continue;
            }
            let Some((id, radius)) = templates.of(&store.0).map(|t| t.spell_focus()) else {
                continue;
            };
            let reach = radius + player_radius + GAME_OBJECT_RADIUS;
            if tf.translation.distance_squared(at.translation) < reach * reach
                && !found.contains(&id)
            {
                found.push(id);
            }
        }
    }
    let mut held = focus.reach.0.lock_recover();
    if held.as_deref() != Some(found.as_slice()) {
        *held = Some(found.clone());
    }
}

pub(super) fn register(app: &mut App) {
    // In `First`: the poses of the frame before, which nothing writes there.
    app.add_systems(First, feed.run_if(crate::ui_script::ingame_ui_up));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Until the feed has run the pair reads met, as the reference's constant; after it, only a
    /// focus it found.
    #[test]
    fn a_focus_reads_met_until_the_feed_has_measured() {
        let reach = Reach::default();
        assert!(reach.met(3));
        reach.set(vec![4]);
        assert!(!reach.met(3));
        assert!(reach.met(4));
    }
}
