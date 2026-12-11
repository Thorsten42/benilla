//! The player's totem slots: a totem summon the player casts (`Spell.dbc` effects 87-90) takes its
//! element's slot, the scan finds its creature (the summon's entry, owned by the player), and the
//! slot empties when that creature leaves the object list, or at the duration when it never came.
//!
//! Follows ClassicAPI's `totem/Tracker.cpp` and `totem/Owner.cpp`.

use crate::net::NetHandlerApp;
use benilla_protocol::{SessionEvent, SessionEventKind};
use benilla_ui::script::{
    pfui_host::totems::{self, Totem},
    UiScript,
};
use bevy::{platform::time::Instant, prelude::*};

struct Active {
    spell: u32,
    entry: u32,
    start: Instant,
    duration: f64,
    guid: Option<u64>,
    /// The totem this one's cast replaced in its slot: the server destroys it only after the
    /// cast's go, so it still stands, with this totem's entry, when the search first runs.
    replaced: Option<u64>,
}
#[derive(Resource, Default)]
struct State {
    owner: Option<u64>,
    active: [Option<Active>; 4],
}

pub(super) fn register(app: &mut App) {
    app.init_resource::<State>();
    app.net_handler(SessionEventKind::SpellGo, receive);
    app.net_handler(SessionEventKind::Disconnected, receive);
    app.net_handler(SessionEventKind::LoggedOut, receive);
    app.add_systems(Update, feed.in_set(super::InputSnapshots));
}

fn summon(display: &benilla_formats::SpellDisplay) -> Option<(usize, u32)> {
    display
        .effects
        .iter()
        .enumerate()
        .find_map(|(index, &effect)| {
            (87..=90).contains(&effect).then(|| {
                (
                    (effect - 87) as usize,
                    display.effect_misc_value[index] as u32,
                )
            })
        })
}

fn receive(
    In(event): In<SessionEvent>,
    mut state: ResMut<State>,
    me: Res<crate::net::SelfGuid>,
    spells: Option<Res<crate::ui_action::Spells>>,
    skill_lines: Option<Res<crate::ui_spellbook::SkillLines>>,
    self_q: Query<&crate::net::ObjectStore, With<crate::net::SelfPlayer>>,
    mods: Res<crate::spell::SpellModifiers>,
) {
    match event {
        SessionEvent::Disconnected { .. } | SessionEvent::LoggedOut => *state = State::default(),
        SessionEvent::SpellGo {
            caster, spell_id, ..
        } if me.0 == Some(caster) => {
            let Some(spells) = spells else { return };
            let Some(display) = spells.catalog.get(spell_id) else {
                return;
            };
            let Some((slot, entry)) = summon(display) else {
                return;
            };
            let skill = crate::spell::spell_skill_value(
                self_q.single().ok(),
                skill_lines.as_ref().map(|lines| &lines.catalog),
                spell_id,
            );
            let duration = spells
                .durations
                .get(display.duration_index)
                .map_or(0, |row| {
                    let levels = display.skill_level(skill) as i32 - display.base_level as i32;
                    mods.apply(
                        display,
                        1,
                        row.base_ms
                            .saturating_add(levels.saturating_mul(row.per_level_ms))
                            .min(row.max_ms),
                    )
                })
                .max(0) as f64
                / 1000.;
            state.owner = Some(caster);
            let replaced = state.active[slot].as_ref().and_then(|old| old.guid);
            state.active[slot] = Some(Active {
                spell: spell_id,
                entry,
                start: Instant::now(),
                duration,
                guid: None,
                replaced,
            });
        }
        _ => {}
    }
}

/// Whether the object `guid` is `totem`'s: the one it already holds, else one of its entry that is
/// the player's totem (`Owner::OfTotem`: made by a totem summon, its owner the charmer or else the
/// creator) and not the totem its cast replaced.
fn totem_object(
    totem: &Active,
    guid: u64,
    entry: Option<u32>,
    owner: Option<u64>,
    is_totem: bool,
    me: Option<u64>,
) -> bool {
    totem.guid.is_none_or(|seen| guid == seen)
        && totem.replaced != Some(guid)
        && entry == Some(totem.entry)
        && is_totem
        && me.is_some()
        && owner == me
}

fn feed(
    script: Option<NonSend<UiScript>>,
    mut state: ResMut<State>,
    me: Res<crate::net::SelfGuid>,
    spells: Option<Res<crate::ui_action::Spells>>,
    actions: Res<crate::ui_action::PlayerActions>,
    names: Option<Res<crate::names::NameCache>>,
    objects: Query<(&crate::net::Guid, &crate::net::ObjectStore)>,
    clock: Res<crate::ui_script::UiClock>,
) {
    let Some(script) = script else { return };
    if state.owner != me.0 {
        state.owner = me.0;
        state.active = std::array::from_fn(|_| None);
    }
    let now = Instant::now();
    let summons_totem = |spell: u32| {
        spells
            .as_ref()
            .and_then(|spells| spells.catalog.get(spell))
            .is_some_and(|display| summon(display).is_some())
    };
    let mut names_of = [None, None, None, None];
    for (slot, active) in state.active.iter_mut().enumerate() {
        let Some(totem) = active else { continue };
        let found = objects.iter().find(|(guid, store)| {
            totem_object(
                totem,
                guid.0,
                store.0.object_entry(),
                store.0.unit_charmed_by().or(store.0.unit_created_by()),
                store.0.unit_created_by_spell().is_some_and(summons_totem),
                me.0,
            )
        });
        match (totem.guid, found) {
            // `CGUnit_C::Disable` → `DestroyTotem`: the creature left the object list.
            (Some(_), None) => *active = None,
            // Never seen: the duration is all there is.
            (None, None)
                if totem.duration > 0.
                    && now.duration_since(totem.start).as_secs_f64() >= totem.duration =>
            {
                *active = None
            }
            (_, Some((guid, store))) => {
                totem.guid = Some(guid.0);
                // `CGUnit_C::GetUnitName`, re-read every tick: the creature record's name.
                names_of[slot] = store.0.object_entry().and_then(|entry| {
                    names
                        .as_ref()?
                        .creature_record(entry)
                        .map(|record| record.name.clone())
                });
            }
            (None, None) => {}
        }
    }
    let mut tools = [0; 4];
    if let Some(spells) = &spells {
        for spell in &actions.spells {
            if let Some(display) = spells.catalog.get(*spell) {
                if let Some((slot, _)) = summon(display) {
                    tools[slot] = display.totems[0];
                }
            }
        }
    }
    let active = std::array::from_fn(|slot| {
        state.active[slot].as_ref().map(|active| {
            let display = spells
                .as_ref()
                .and_then(|spells| spells.catalog.get(active.spell));
            let offset = if active.start >= clock.anchor {
                active.start.duration_since(clock.anchor).as_secs_f64()
            } else {
                -clock.anchor.duration_since(active.start).as_secs_f64()
            };
            Totem {
                spell_id: active.spell,
                guid: active.guid,
                name: names_of[slot].clone(),
                icon: display.and_then(|display| display.icon.clone()),
                start: clock.ui_now + offset,
                duration: active.duration,
            }
        })
    });
    totems::set(script.lua(), active, tools);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A re-dropped totem's record binds the new object, never the old one still standing.
    #[test]
    fn a_new_totem_does_not_adopt_the_one_its_cast_replaced() {
        let mut totem = Active {
            spell: 3599,
            entry: 2523,
            start: Instant::now(),
            duration: 30.0,
            guid: None,
            replaced: Some(0x10),
        };
        let me = Some(1);
        assert!(!totem_object(&totem, 0x10, Some(2523), me, true, me));
        assert!(totem_object(&totem, 0x11, Some(2523), me, true, me));
        assert!(!totem_object(&totem, 0x11, Some(9999), me, true, me));
        assert!(!totem_object(&totem, 0x11, Some(2523), Some(2), true, me));
        // A creature of the entry the player made by any spell but a totem summon is no totem.
        assert!(!totem_object(&totem, 0x11, Some(2523), me, false, me));
        assert!(!totem_object(&totem, 0x11, Some(2523), None, true, None));
        totem.guid = Some(0x11);
        assert!(!totem_object(&totem, 0x12, Some(2523), me, true, me));
        assert!(totem_object(&totem, 0x11, Some(2523), me, true, me));
    }
}
