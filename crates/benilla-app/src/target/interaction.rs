//! What ClassicAPI's interaction tests ask of a held object, by the classifier's own rules: the
//! loot cursor's able test with `CanLootNow`'s tests of the player's own state, and the distances
//! the cursors gray by.
//!
//! Follows ClassicAPI's `unit/Interaction.cpp`.

use benilla_protocol::messages::ObjectType;
use benilla_ui::script::pfui_host::interaction::Interaction;
use bevy::prelude::*;

use super::{
    go_destroyed, go_handler_range, melee_reach, CursorInputs, InteractReach, Reach, GO_TYPE_CHAIR,
    SERVICE_RANGE_SQ, UNIT_FLAG_SKINNABLE,
};

/// A chair's range past its own 100 yd: the seats' 3 yd.
const CHAIR_RANGE: f32 = 3.0;

impl InteractReach<'_, '_> {
    /// Whether the held object `entity` (`guid`) is what `is` asks; `falling` is the player's
    /// `MOVEFLAG_FALLING`.
    pub(crate) fn answers(
        &self,
        entity: Entity,
        guid: u64,
        is: Interaction,
        falling: bool,
    ) -> bool {
        let CursorInputs { units, .. } = &self.inputs;
        let Ok((_, Some(store), _)) = units.get(entity) else {
            return false;
        };
        let game_object = match store.0.object_type() {
            Some(ObjectType::GameObject) => true,
            Some(ObjectType::Unit | ObjectType::Player) => false,
            _ => return false,
        };
        match is {
            Interaction::GameObject => game_object,
            // Deviation: the DLL answers off its list of the last 100 ms, benilla off the world at
            // the call, because the list holds the target alone while no soft side is on.
            Interaction::Candidate => {
                self.in_gather_range(entity, guid)
                    && self.of(entity, guid, game_object) != Reach::None
            }
            Interaction::Loot => !game_object && self.has_loot(entity, guid, falling),
            Interaction::InRange if game_object => self.object_in_range(entity),
            Interaction::InRange => self.unit_in_range(entity, guid),
        }
    }

    fn dist_sq(&self, entity: Entity) -> Option<f32> {
        let CursorInputs { units, self_q, .. } = &self.inputs;
        let at = units.get(entity).ok()?.0.translation;
        Some(at.distance_squared(self_q.single().ok()?.0.translation))
    }

    /// `Priority.cpp`'s `Admit`, its distances and whom it leaves out: the player, and a unit the
    /// player possesses.
    fn in_gather_range(&self, entity: Entity, guid: u64) -> bool {
        let CursorInputs {
            units,
            self_q,
            relations,
            ..
        } = &self.inputs;
        let (Ok((_, Some(store), _)), Ok((_, me)), Some(my_guid), Some(dist_sq)) = (
            units.get(entity),
            self_q.single(),
            relations.me().map(|me| me.guid),
            self.dist_sq(entity),
        ) else {
            return false;
        };
        let reach = me.0.unit_combat_reach();
        guid != my_guid
            && crate::pfui::soft_target::gather_range(&store.0, my_guid, reach)
                .is_some_and(|range| dist_sq <= range * range)
    }

    /// `HasLootInteraction`: a dead unit with loot the player can take now, or is looting.
    /// `CanLootNow 0x5ec110` goes on past its reach and the held loot to the player's own state
    /// (`0x5ec1fa`-`0x5ec22e`): alive, not falling, not stunned and in control.
    fn has_loot(&self, entity: Entity, guid: u64, falling: bool) -> bool {
        let CursorInputs {
            units,
            self_q,
            loot_latch,
            approach,
            lock,
            own_control,
            ..
        } = &self.inputs;
        let (Ok((_, Some(store), _)), Ok((_, me)), Some(dist_sq)) =
            (units.get(entity), self_q.single(), self.dist_sq(entity))
        else {
            return false;
        };
        if !(store.0.unit_is_dead() && store.0.unit_lootable()) {
            return false;
        }
        if let Some(held) = loot_latch.0 {
            return held == guid;
        }
        let reach = melee_reach(store, me);
        (crate::player::can_auto_interact(approach.enabled, Some(me), lock)
            || dist_sq <= reach * reach)
            && !me.0.is_dead_or_ghost()
            && !falling
            && me.0.unit_flags() & crate::player::UNIT_FLAG_STUNNED == 0
            && !own_control.0
    }

    /// `UnitInRange`: the loot reach for a unit to loot and the skinning spell's, which is the
    /// same melee reach, for one to skin; else the NPC range.
    fn unit_in_range(&self, entity: Entity, guid: u64) -> bool {
        let CursorInputs {
            units,
            self_q,
            learned,
            relations,
            ..
        } = &self.inputs;
        let (Ok((_, Some(store), _)), Ok((_, me)), Some(dist_sq)) =
            (units.get(entity), self_q.single(), self.dist_sq(entity))
        else {
            return false;
        };
        let lootable = store.0.unit_is_dead() && store.0.unit_lootable();
        // `SkinSpell`: the learned spell that takes from this corpse.
        let skins = || {
            if store.0.unit_flags() & UNIT_FLAG_SKINNABLE == 0 {
                return false;
            }
            if store.0.object_type() != Some(ObjectType::Player) {
                return learned.skinning.is_some();
            }
            let rel = relations.get();
            learned.skin_player_corpse.is_some()
                && !relations
                    .me()
                    .is_some_and(|me| rel.can_assist(&me, &relations.unit_of(guid, store)))
        };
        if lootable || skins() {
            let reach = melee_reach(store, me);
            return dist_sq <= reach * reach;
        }
        dist_sq <= SERVICE_RANGE_SQ
    }

    /// `GameObjectInRange`: the range of the spell that opens its lock, else its type's own, which
    /// for a chair is the seats'; a destroyed object with no opener is never in range.
    fn object_in_range(&self, entity: Entity) -> bool {
        let CursorInputs {
            units,
            self_q,
            go_inputs,
            opener_reach,
            player_actions,
            ..
        } = &self.inputs;
        let (Ok((_, Some(store), anim)), Ok((_, me)), Some(dist_sq)) =
            (units.get(entity), self_q.single(), self.dist_sq(entity))
        else {
            return false;
        };
        let state = crate::go_anim::go_state(anim, store);
        let opener =
            opener_reach.go_opener(go_inputs, (store, state), &player_actions.openers, Some(me));
        if go_destroyed(state, opener.spell) {
            return false;
        }
        let range = opener
            .range
            .unwrap_or_else(|| match store.0.gameobject_type_id() {
                GO_TYPE_CHAIR => CHAIR_RANGE,
                other => go_handler_range(other),
            });
        dist_sq <= range * range
    }
}
