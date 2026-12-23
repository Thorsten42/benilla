//! Feed visible template identities and the complete known-spell set, including hidden talents.

use benilla_ui::script::{pfui_host::units, UiScript};
use bevy::prelude::*;

pub(super) fn register(app: &mut App) {
    app.add_systems(
        Update,
        (
            seat_tokens
                .in_set(crate::ui_script::UiFeed)
                .before(super::InputSnapshots),
            (feed, speeds).in_set(super::InputSnapshots),
        ),
    );
}

/// The units the stock tokens name now, ahead of the layer's feeds, which hold the VM with no host
/// lent: they walk the group and resolve tokens off the VM's copy, which nothing else fills.
fn seat_tokens(
    script: Option<NonSend<UiScript>>,
    tokens: crate::ui_unit::UnitTokens,
    selection: Res<crate::target::Selection>,
) {
    let Some(script) = script else { return };
    let guids = tokens.reach(&selection, Some(units::mouseover_guid(script.lua())));
    // No player object yet: the world entry seats our guid alone.
    if guids.player != 0 {
        units::seat_guids(script.lua(), guids);
    }
}

/// Our own mover's speed follows its move flags through the reference's selector; a remote
/// unit's is the speed its motion is being advanced with.
fn speeds(
    script: Option<NonSend<UiScript>>,
    player: Option<Res<crate::player::Player>>,
    units: Query<(
        &crate::net::Guid,
        &crate::net::UnitSpeeds,
        Option<&crate::net::RemoteMotion>,
        Has<crate::net::SelfPlayer>,
    )>,
) {
    let Some(script) = script else { return };
    benilla_ui::script::pfui_host::units::set_player_move_flags(
        script.lua(),
        player.as_ref().map_or(0, |player| player.move_flags()),
    );
    benilla_ui::script::pfui_host::player_stats::set_speeds(
        script.lua(),
        units.iter().map(|(guid, speeds, motion, own)| {
            let current = if own {
                player.as_ref().map_or(0.0, |player| {
                    crate::net::current_speed(&speeds.0, player.move_flags())
                })
            } else {
                motion.map_or(0.0, |motion| motion.speed)
            };
            (guid.0, [current, speeds.0.run, speeds.0.swim])
        }),
    );
}

fn feed(
    script: Option<NonSend<UiScript>>,
    objects: Query<(&crate::net::Guid, Ref<crate::net::ObjectStore>)>,
    self_q: Query<&crate::net::ObjectStore, With<crate::net::SelfPlayer>>,
    mut removed: RemovedComponents<crate::net::ObjectStore>,
    actions: Res<crate::ui_action::PlayerActions>,
    spells: Option<Res<crate::ui_action::Spells>>,
    pet_bar: Option<Res<crate::ui_pet::PetBar>>,
    mut memo: Local<crate::ui_script::VmMemo<bool>>,
) {
    let Some(script) = script else { return };
    let had_removed = removed.read().count() != 0;
    let fresh = !*memo.get(&script);
    let player = self_q.single().ok();
    benilla_ui::script::pfui_host::player_stats::set_damage(
        script.lua(),
        std::array::from_fn(|school| {
            player.map_or(0, |store| {
                i64::from(
                    store
                        .0
                        .player_mod_damage_done_pos(school as u8)
                        .unwrap_or(0),
                ) + i64::from(
                    store
                        .0
                        .player_mod_damage_done_neg(school as u8)
                        .unwrap_or(0),
                )
            })
        }),
    );
    if fresh || actions.is_changed() {
        units::set_known_spells(script.lua(), actions.spells.iter().copied());
    }
    let pet_changed = pet_bar.as_ref().is_some_and(|bar| bar.is_changed());
    if let Some(spells) = spells
        .as_ref()
        .filter(|s| fresh || actions.is_changed() || s.is_changed() || pet_changed)
    {
        // The player's spells and their pet's book (a Felhunter's Spell Lock).
        let pet_book = pet_bar
            .iter()
            .flat_map(|bar| bar.spells.spells.iter().map(|entry| entry.action()));
        benilla_ui::script::pfui_host::interrupts::set_capability(
            script.lua(),
            super::interrupts::capability(
                actions.spells.iter().copied().chain(pet_book),
                &spells.catalog,
            ),
        );
        // What the combat log replay reads of the spell table, its loader off the main thread.
        if !spells.catalog.is_empty() && benilla_pfui::replay::wants_spell_facts() {
            benilla_pfui::replay::set_spell_facts(super::interrupts::replay_facts(spells));
        }
    }
    if fresh || had_removed || objects.iter().any(|(_, object)| object.is_changed()) {
        // UpdateFields_1_12_1.h: UNIT_MOD_CAST_SPEED follows UNIT_FIELD_BYTES_1 (138).
        benilla_ui::script::pfui_host::player_stats::set_cast_speeds(
            script.lua(),
            objects.iter().filter_map(|(guid, object)| {
                object
                    .is_unit()
                    .then(|| {
                        object
                            .0
                            .raw_fields()
                            .take_while(|(index, _)| *index <= 139)
                            .find_map(|(index, bits)| {
                                (index == 139).then_some((guid.0, f32::from_bits(bits)))
                            })
                    })
                    .flatten()
            }),
        );
        units::set_raw_units(
            script.lua(),
            objects
                .iter()
                .filter(|(_, object)| object.is_unit())
                .map(|(guid, object)| {
                    let base = benilla_protocol::messages::field::FIELD_UNIT_AURAAPPLICATIONS;
                    let mut words = [0u32; 12];
                    for (index, word) in object.0.raw_fields() {
                        if (base..base + 12).contains(&index) {
                            words[(index - base) as usize] = word;
                        }
                    }
                    (
                        guid.0,
                        units::RawUnit {
                            health: object.0.unit_health(),
                            form: object.0.unit_shapeshift_form(),
                            mount_display: object.0.unit_mount_display_id(),
                            sheath: object.0.unit_sheath_state().unwrap_or(0),
                            stealthed: object.0.unit_is_stealthed(),
                            stand_state: object.0.unit_stand_state(),
                            channel_spell: object.0.unit_channel_spell(),
                            channel_object: object.0.unit_channel_object().unwrap_or(0),
                            auras: (0..benilla_protocol::messages::UNIT_AURA_SLOTS)
                                .map(|slot| object.0.unit_aura(slot).map_or(0, |a| a.spell_id))
                                .collect(),
                            applications: (0u16..48)
                                .map(|slot| {
                                    let word = words[(slot / 4) as usize];
                                    ((word >> ((slot % 4) * 8)) & 255) as u8
                                })
                                .collect(),
                        },
                    )
                }),
        );
        units::set_creature_ids(
            script.lua(),
            objects.iter().filter_map(|(guid, object)| {
                let high = guid.0 >> 48;
                (high == 0xf130 || high == 0xf140)
                    .then(|| object.0.object_entry().map(|id| (guid.0, id)))
                    .flatten()
            }),
        );
        units::set_powers(
            script.lua(),
            objects.iter().filter_map(|(guid, object)| {
                let high = guid.0 >> 48;
                if high != 0 && high != 0xf130 && high != 0xf140 {
                    return None;
                }
                object.0.unit_bytes_0().map(|_| {
                    (
                        guid.0,
                        units::Power {
                            kind: object.0.unit_power_type(),
                            current: std::array::from_fn(|index| object.0.unit_power(index as u8)),
                            maximum: std::array::from_fn(|index| {
                                object.0.unit_max_power(index as u8)
                            }),
                        },
                    )
                })
            }),
        );
    }
    *memo.get(&script) = true;
}

#[cfg(test)]
#[path = "token_alias_tests.rs"]
mod token_alias_tests;

/// ClassicAPI's `COMBO_TARGET_CHANGED` (`target/ComboPoints.cpp`): the player's combo target
/// field changed, as the field watch saw it (`crate::field_watch`).
pub(crate) fn combo_target_changed(lua: &benilla_ui::mlua::Lua) {
    benilla_ui::script::pfui_host::fire_pfui_event(lua, "COMBO_TARGET_CHANGED", Vec::new());
}

/// ClassicAPI's generic power events for a combo point change (`target/ComboPoints.cpp`'s
/// `CountChanged`, `Unit::PowerEvents::SignalComboPoints`): `UNIT_POWER_UPDATE` and
/// `UNIT_POWER_FREQUENT` with `"COMBO_POINTS"`, once per token naming the player, after the
/// engine's own `PLAYER_COMBO_POINTS` (the DLL's watch on the byte is added after the engine's).
pub(crate) fn combo_points_changed(lua: &benilla_ui::mlua::Lua) {
    use benilla_ui::script::{pfui_host, ScriptValue};
    let player = pfui_host::units::player_guid(lua);
    if player == 0 {
        return;
    }
    for event in ["UNIT_POWER_UPDATE", "UNIT_POWER_FREQUENT"] {
        pfui_host::fire_unit_event(
            lua,
            event,
            player,
            vec![ScriptValue::Str("COMBO_POINTS".into())],
        );
    }
}

/// ClassicAPI's `SELF_RES_SPELL_CHANGED` (`death/SelfResurrect.cpp`): the active player's
/// `PLAYER_SELF_RES_SPELL` changed, no payload.
pub(crate) fn self_res_spell_changed(lua: &benilla_ui::mlua::Lua) {
    benilla_ui::script::pfui_host::fire_pfui_event(lua, "SELF_RES_SPELL_CHANGED", Vec::new());
}

/// ClassicAPI's `LEARNED_SPELL_IN_SKILL_LINE(spellID, skillLineIndex, isGuildPerkSpell)`
/// (`spell/Learn.cpp`): a notified learn that got a spellbook slot, in tab `tab`; the guild perk
/// flag is nil (no such spell on this client).
pub(crate) fn learned_in_skill_line(lua: &benilla_ui::mlua::Lua, spell: u32, tab: i64) {
    use benilla_ui::script::ScriptValue;
    benilla_ui::script::pfui_host::fire_pfui_event(
        lua,
        "LEARNED_SPELL_IN_SKILL_LINE",
        vec![
            ScriptValue::Int(i64::from(spell)),
            ScriptValue::Int(tab),
            ScriptValue::Nil,
        ],
    );
}
