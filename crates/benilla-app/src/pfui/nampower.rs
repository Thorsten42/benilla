//! Nampower's spell, aura, heal and swing events (`spellevents.cpp`, `spellchannel.cpp`,
//! `autoattack.cpp`, `auras.cpp`), projected from the packets the client receives. Follows
//! Nampower v4.6.1.
// Deviation: SPELL_START's item is always 0 and neither START nor GO carries its corpse target's
// owner (the 9th and 8th argument): the event decoder keeps no item guid for a start and no corpse
// target, and only NampowerSettings' debug print reads them. AUTO_ATTACK's sub-damage count is nil,
// the decoder sums the blocks without keeping their number.

use super::casts::duration;
use crate::net::NetHandlerApp;
use benilla_pfui::nampower as api;
use benilla_protocol::{messages::PeriodicTick, SessionEvent, SessionEventKind};
use benilla_ui::script::{ScriptValue as V, UiScript};
use bevy::prelude::*;
use std::collections::HashSet;

#[derive(Resource, Default)]
struct Events(Vec<SessionEvent>);

#[cfg(test)]
#[path = "focus_session_tests.rs"]
mod focus_session_tests;

#[cfg(test)]
#[path = "spell_retry_tests.rs"]
mod retry_tests;

pub(super) fn register(app: &mut App) {
    app.init_resource::<Events>();
    app.net_handler(SessionEventKind::SpellStart, receive);
    app.net_handler(SessionEventKind::SpellGo, receive);
    app.net_handler(SessionEventKind::SpellFailedOther, receive);
    app.net_handler(SessionEventKind::CastResult, receive);
    app.net_handler(SessionEventKind::SpellDelayed, receive);
    app.net_handler(SessionEventKind::ChannelStart, receive);
    app.net_handler(SessionEventKind::ChannelUpdate, receive);
    app.net_handler(SessionEventKind::AuraDuration, receive);
    app.net_handler(SessionEventKind::SpellHealLog, receive);
    app.net_handler(SessionEventKind::PeriodicAuraLog, receive);
    app.net_handler(SessionEventKind::AttackerState, receive);
    app.net_handler(SessionEventKind::SpellDamageLog, receive);
    app.net_handler(SessionEventKind::SpellEnergizeLog, receive);
    app.net_handler(SessionEventKind::SpellLogMiss, receive);
    app.net_handler(SessionEventKind::ProcResist, receive);
    app.net_handler(SessionEventKind::SpellOrDamageImmune, receive);
    app.net_handler(SessionEventKind::SpellDispelLog, receive);
    app.net_handler(SessionEventKind::DamageShield, receive);
    app.net_handler(SessionEventKind::EnvironmentalDamageLog, receive);
    app.net_handler(SessionEventKind::Disconnected, receive);
    app.net_handler(SessionEventKind::LoggedOut, receive);
    app.add_systems(
        Update,
        feed.in_set(crate::ui_script::UiFeed)
            .after(super::spells::SpellSnapshots)
            .after(super::casts::CastFeed)
            .run_if(crate::ui_script::ingame_ui_up),
    );
    app.add_systems(
        Update,
        aura_edges
            .in_set(crate::ui_script::UiFeed)
            .after(crate::ui_unit::UnitFeed)
            .after(crate::ui_aura::pfui::VisibleFeed)
            .run_if(crate::ui_script::ingame_ui_up),
    );
}

fn receive(
    In(event): In<SessionEvent>,
    mut events: ResMut<Events>,
    script: Option<NonSend<UiScript>>,
    focus: Res<super::SessionFocus>,
) {
    match event {
        SessionEvent::Disconnected { .. } | SessionEvent::LoggedOut => {
            events.0.clear();
            focus.0.clear();
            if let Some(script) = script {
                benilla_ui::script::pfui_host::units::clear_focus(script.lua());
                super::spell_queue::reset(&script);
                api::reset(script.lua());
            }
        }
        SessionEvent::SpellStart { .. }
        | SessionEvent::SpellGo { .. }
        | SessionEvent::SpellFailedOther { .. }
        | SessionEvent::CastResult { .. }
        | SessionEvent::SpellDelayed { .. }
        | SessionEvent::ChannelStart { .. }
        | SessionEvent::ChannelUpdate { .. }
        | SessionEvent::AuraDuration { .. }
        | SessionEvent::SpellHealLog { .. }
        | SessionEvent::PeriodicAuraLog { .. }
        | SessionEvent::SpellDamageLog(_)
        | SessionEvent::SpellEnergizeLog(_)
        | SessionEvent::SpellLogMiss(_)
        | SessionEvent::ProcResist(_)
        | SessionEvent::SpellOrDamageImmune(_)
        | SessionEvent::SpellDispelLog(_)
        | SessionEvent::DamageShield(_)
        | SessionEvent::EnvironmentalDamageLog(_)
        | SessionEvent::AttackerState(_) => events.0.push(event),
        _ => (),
    }
}
/// Nampower's `UNIT_DIED` hook, after the death line `0x62c160` for `guid`.
pub(crate) fn unit_died(world: &mut World, guid: u64) {
    let Some(script) = world.get_non_send_resource::<UiScript>() else {
        return;
    };
    if api::installed(script.lua()) {
        api::unit_died(script.lua(), guid);
    }
}

fn guid(g: u64) -> V {
    V::Str(format!("0x{g:016X}"))
}
fn int(n: impl Into<i64>) -> V {
    V::Int(n.into())
}

#[allow(clippy::too_many_arguments)]
fn feed(
    script: Option<NonSend<UiScript>>,
    mut events: ResMut<Events>,
    me: Res<crate::net::SelfGuid>,
    spells: Option<Res<crate::ui_action::Spells>>,
    objects: crate::net::Objects,
    mods: Res<crate::spell::SpellModifiers>,
    cooldowns: Option<Res<crate::spell::Cooldowns>>,
    mut channel: Local<crate::ui_script::VmMemo<Option<u32>>>,
) {
    let Some(script) = script else {
        events.0.clear();
        return;
    };
    let channel = channel.get(&script);
    let lua = script.lua();
    let me = me.0.unwrap_or(0);
    for event in events.0.drain(..) {
        match event {
            SessionEvent::SpellStart {
                caster,
                spell_id,
                target,
                cast_flags,
                cast_time_ms,
                ..
            } => {
                if caster == me {
                    super::spell_queue::accept(&script, spell_id);
                }
                api::target(lua, caster, target.unwrap_or(0));
                let def = spells.as_ref().and_then(|s| s.catalog.get(spell_id));
                let channel = def.is_some_and(|s| s.attributes_ex & 0x44 != 0);
                let auto_repeat = def.is_some_and(|s| s.auto_repeat());
                let duration = spells.as_ref().zip(def).map_or(0, |(s, d)| {
                    duration(
                        s,
                        d,
                        objects.object(caster),
                        (caster == me).then_some(&*mods),
                    )
                });
                api::fire(
                    lua,
                    Some("NP_EnableSpellStartEvents"),
                    if caster == me {
                        "SPELL_START_SELF"
                    } else {
                        "SPELL_START_OTHER"
                    },
                    vec![
                        int(0),
                        int(spell_id),
                        guid(caster),
                        guid(target.unwrap_or(0)),
                        int(cast_flags),
                        int(cast_time_ms),
                        int(if channel && !auto_repeat {
                            duration.max(0)
                        } else {
                            0
                        }),
                        // Auto-repeat first, then channeled (`TriggerSpellStartEvent`).
                        int(if auto_repeat {
                            2
                        } else if channel {
                            1
                        } else {
                            0
                        }),
                    ],
                );
            }
            SessionEvent::SpellGo {
                caster,
                spell_id,
                target,
                cast_flags,
                hits,
                misses,
                item_caster,
                ..
            } => {
                if caster == me {
                    super::spell_queue::accept(&script, spell_id);
                }
                for m in &misses {
                    miss(lua, me, caster, m.target, spell_id, m.info);
                }
                let item = item_caster
                    .and_then(|g| objects.object(g))
                    .and_then(|o| o.object_entry())
                    .unwrap_or(0);
                api::fire(
                    lua,
                    Some("NP_EnableSpellGoEvents"),
                    if caster == me {
                        "SPELL_GO_SELF"
                    } else {
                        "SPELL_GO_OTHER"
                    },
                    vec![
                        int(item),
                        int(spell_id),
                        guid(caster),
                        guid(target.unwrap_or(0)),
                        int(cast_flags),
                        int(hits.len() as i64),
                        int(misses.len() as i64),
                    ],
                );
                if let Some((spells, def)) = spells
                    .as_ref()
                    .and_then(|s| s.catalog.get(spell_id).map(|d| (s, d)))
                {
                    let duration = duration(
                        spells,
                        def,
                        objects.object(caster),
                        (caster == me).then_some(&*mods),
                    );
                    for i in 0..3 {
                        if !AURA_EFFECTS.contains(&def.effects[i]) {
                            continue;
                        }
                        for target in aura_cast_targets(
                            caster,
                            &hits,
                            def.effect_implicit_target_a[i],
                            def.effect_implicit_target_b[i],
                        ) {
                            let cap = objects.object(target).map_or(0, |store| {
                                let buffs = store.unit_auras().filter(|a| a.slot < 32).count();
                                let debuffs = store.unit_auras().filter(|a| a.slot >= 32).count();
                                i64::from(buffs >= 32) | (i64::from(debuffs >= 16) << 1)
                            });
                            api::fire(
                                lua,
                                Some("NP_EnableAuraCastEvents"),
                                if target == me && me != 0 {
                                    "AURA_CAST_ON_SELF"
                                } else {
                                    "AURA_CAST_ON_OTHER"
                                },
                                vec![
                                    int(spell_id),
                                    guid(caster),
                                    if target == 0 { V::Nil } else { guid(target) },
                                    int(def.effects[i]),
                                    int(def.effect_apply_aura[i]),
                                    int(def.effect_amplitude[i]),
                                    int(def.effect_misc_value[i]),
                                    int(duration),
                                    int(cap),
                                ],
                            );
                        }
                    }
                }
            }
            SessionEvent::CastResult {
                spell_id,
                success,
                reason,
                ..
            } => {
                if success {
                    super::spell_queue::accept(&script, spell_id);
                } else {
                    // The spell's own cooldown; the GCD's leg (`global`) is left out.
                    let cooldown = spells
                        .as_ref()
                        .and_then(|s| s.catalog.get(spell_id))
                        .zip(cooldowns.as_ref())
                        .map_or(0, |(def, c)| {
                            if let Some(item) = super::spell_queue::sent_item(&script, spell_id) {
                                return item.cooldown_ms(c, spell_id, def);
                            }
                            let info = c.info(
                                spell_id,
                                0,
                                Some(def),
                                bevy::platform::time::Instant::now(),
                            );
                            if info.global {
                                0
                            } else {
                                info.remaining_ms
                            }
                        });
                    super::spell_queue::reject(&script, spell_id, reason.unwrap_or(0), cooldown);
                    if let Some(args) = failed_self(spell_id, reason.unwrap_or(0), true) {
                        benilla_pfui::nampower::spell_failed(lua, spell_id);
                        api::fire(lua, None, "SPELL_FAILED_SELF", args);
                    }
                }
            }
            SessionEvent::SpellFailedOther { caster, spell_id } => api::fire(
                lua,
                None,
                "SPELL_FAILED_OTHER",
                vec![guid(caster), int(spell_id)],
            ),
            SessionEvent::SpellDelayed { caster, delay_ms } => api::fire(
                lua,
                None,
                if caster == me {
                    "SPELL_DELAYED_SELF"
                } else {
                    "SPELL_DELAYED_OTHER"
                },
                vec![guid(caster), int(delay_ms)],
            ),
            SessionEvent::ChannelStart {
                spell_id,
                duration_ms,
            } => {
                // The player's target (`UnitGetTargetGuid`); the channel object comes later.
                let target = objects
                    .object(me)
                    .and_then(|s| s.unit_target())
                    .unwrap_or(0);
                api::target(lua, me, target);
                // A far-sight channel (mind control and its kin) keeps no channel state, so its
                // updates name spell 0.
                let far_sight = spells
                    .as_ref()
                    .and_then(|s| s.catalog.get(spell_id))
                    .is_none_or(|d| d.attributes_ex & SPELL_ATTR_EX_TOGGLE_FARSIGHT != 0)
                    || matches!(spell_id, 19832 | 23014 | 13180);
                *channel = (duration_ms > 0 && !far_sight).then_some(spell_id);
                api::fire(
                    lua,
                    None,
                    "SPELL_CHANNEL_START",
                    vec![int(spell_id), guid(target), int(duration_ms)],
                );
            }
            SessionEvent::ChannelUpdate { remaining_ms } => {
                // The engine's channel target as it stands (`ChannelTargetGuid`).
                let target = objects
                    .object(me)
                    .and_then(|s| s.unit_channel_object())
                    .unwrap_or(0);
                api::fire(
                    lua,
                    None,
                    "SPELL_CHANNEL_UPDATE",
                    vec![int(channel.unwrap_or(0)), guid(target), int(remaining_ms)],
                );
                if remaining_ms == 0 {
                    *channel = None;
                }
            }
            SessionEvent::AuraDuration { slot, remaining_ms } => {
                let spell = objects
                    .object(me)
                    .and_then(|s| s.unit_auras().find(|a| a.slot == slot))
                    .map_or(0, |a| a.spell_id);
                // A negative span is no duration (`ui_aura::AuraDurations::set`), 0 to the extension.
                api::update_duration(lua, slot, spell, u32::try_from(remaining_ms).unwrap_or(0));
                // `GetWowTimeMs()` plus the span, 0 for none or a negative one.
                let expiration = if remaining_ms > 0 {
                    ((api::now(lua) * 1000.0) as i64 + i64::from(remaining_ms)) & 0xFFFF_FFFF
                } else {
                    0
                };
                api::fire(
                    lua,
                    None,
                    if slot < 32 {
                        "BUFF_UPDATE_DURATION_SELF"
                    } else {
                        "DEBUFF_UPDATE_DURATION_SELF"
                    },
                    vec![int(slot), int(remaining_ms), int(expiration), int(spell)],
                );
            }
            SessionEvent::SpellHealLog(h) => heal(
                lua, me, h.target, h.healer, h.spell_id, h.amount, h.critical, false,
            ),
            SessionEvent::PeriodicAuraLog(h) => {
                let def = spells.as_ref().and_then(|s| s.catalog.get(h.spell_id));
                for tick in h.ticks {
                    match tick {
                        PeriodicTick::Heal { amount } => {
                            heal(lua, me, h.target, h.caster, h.spell_id, amount, false, true)
                        }
                        PeriodicTick::Energize { power, amount } => {
                            energize(lua, me, h.target, h.caster, h.spell_id, power, amount, true)
                        }
                        PeriodicTick::Damage {
                            amount,
                            school,
                            absorb,
                            resist,
                        } => damage(
                            lua,
                            me,
                            Damage {
                                target: h.target,
                                caster: h.caster,
                                spell: h.spell_id,
                                amount,
                                school,
                                absorb,
                                blocked: 0,
                                resist,
                                hit_info: 0,
                                effects: def.map_or([0; 3], |d| d.effects),
                                aura: def
                                    .and_then(|d| {
                                        d.effect_apply_aura
                                            .into_iter()
                                            .find(|a| matches!(a, 3 | 89))
                                    })
                                    .unwrap_or(3),
                            },
                        ),
                        PeriodicTick::ManaLeech { .. } => (),
                    }
                }
            }
            SessionEvent::SpellDamageLog(h) => damage(
                lua,
                me,
                Damage {
                    target: h.target,
                    caster: h.attacker,
                    spell: h.spell_id,
                    amount: h.damage,
                    school: u32::from(h.school),
                    absorb: h.absorb,
                    blocked: h.blocked,
                    resist: h.resist,
                    hit_info: h.hit_info,
                    effects: spells
                        .as_ref()
                        .and_then(|s| s.catalog.get(h.spell_id))
                        .map_or([0; 3], |d| d.effects),
                    aura: 0,
                },
            ),
            SessionEvent::SpellEnergizeLog(h) => energize(
                lua, me, h.target, h.caster, h.spell_id, h.power, h.amount, false,
            ),
            SessionEvent::SpellLogMiss(h) => {
                for (target, info) in h.misses {
                    miss(lua, me, h.caster, target, h.spell_id, info);
                }
            }
            SessionEvent::ProcResist(h) => miss(lua, me, h.caster, h.target, h.spell_id, 2),
            SessionEvent::SpellOrDamageImmune(h) => {
                miss(lua, me, h.caster, h.target, h.spell_id, 7)
            }
            SessionEvent::SpellDispelLog(h) if h.caster != 0 => {
                for spell in h.spell_ids {
                    api::fire(
                        lua,
                        None,
                        side(
                            h.caster == me,
                            "SPELL_DISPEL_BY_SELF",
                            "SPELL_DISPEL_BY_OTHER",
                        ),
                        vec![guid(h.caster), guid(h.victim), int(spell)],
                    );
                }
            }
            SessionEvent::DamageShield(h) if h.victim != 0 => api::fire(
                lua,
                None,
                side(h.victim == me, "DAMAGE_SHIELD_SELF", "DAMAGE_SHIELD_OTHER"),
                vec![
                    guid(h.victim),
                    guid(h.attacker),
                    int(h.damage),
                    int(h.school),
                ],
            ),
            SessionEvent::EnvironmentalDamageLog(h) if h.victim != 0 => api::fire(
                lua,
                None,
                side(
                    h.victim == me,
                    "ENVIRONMENTAL_DMG_SELF",
                    "ENVIRONMENTAL_DMG_OTHER",
                ),
                vec![
                    guid(h.victim),
                    int(h.damage_type),
                    int(h.damage),
                    int(h.absorb),
                    int(h.resist),
                ],
            ),
            SessionEvent::AttackerState(a) => {
                // The stock decoder aggregates damage components; their original count is unknown.
                api::fire(
                    lua,
                    Some("NP_EnableAutoAttackEvents"),
                    if a.attacker == me {
                        "AUTO_ATTACK_SELF"
                    } else {
                        "AUTO_ATTACK_OTHER"
                    },
                    vec![
                        guid(a.attacker),
                        guid(a.victim),
                        int(a.damage),
                        int(a.hit_info),
                        int(a.victim_state),
                        V::Nil,
                        int(a.blocked),
                        int(a.absorb),
                        int(a.resist),
                    ],
                );
            }
            SessionEvent::Disconnected { .. } | SessionEvent::LoggedOut => {
                super::spell_queue::clear(&script);
                api::reset(lua);
                *channel = None;
            }
            _ => (),
        }
    }
}

fn side(own: bool, mine: &'static str, other: &'static str) -> &'static str {
    if own {
        mine
    } else {
        other
    }
}

/// `TriggerSpellMissEvent`.
fn miss(lua: &benilla_pfui::Lua, me: u64, caster: u64, target: u64, spell: u32, info: u8) {
    api::fire(
        lua,
        None,
        side(caster == me, "SPELL_MISS_SELF", "SPELL_MISS_OTHER"),
        vec![guid(caster), guid(target), int(spell), int(info)],
    );
}

/// `TriggerSpellEnergizeEvent`.
#[allow(clippy::too_many_arguments)]
fn energize(
    lua: &benilla_pfui::Lua,
    me: u64,
    target: u64,
    caster: u64,
    spell: u32,
    power: u32,
    amount: u32,
    periodic: bool,
) {
    const GATE: Option<&str> = Some("NP_EnableSpellEnergizeEvents");
    let args = vec![
        guid(target),
        guid(caster),
        int(spell),
        int(power),
        int(amount),
        int(i64::from(periodic)),
    ];
    api::fire(
        lua,
        GATE,
        side(
            caster == me,
            "SPELL_ENERGIZE_BY_SELF",
            "SPELL_ENERGIZE_BY_OTHER",
        ),
        args.clone(),
    );
    if target == me {
        api::fire(lua, GATE, "SPELL_ENERGIZE_ON_SELF", args);
    }
}

struct Damage {
    target: u64,
    caster: u64,
    spell: u32,
    amount: u32,
    school: u32,
    absorb: u32,
    blocked: u32,
    resist: i32,
    hit_info: u32,
    effects: [u32; 3],
    aura: u32,
}

/// `TriggerSpellDamageEvent`: the mitigation as "absorb,blocked,resist", the spell's three effects
/// and the ticking aura's type as one list.
fn damage(lua: &benilla_pfui::Lua, me: u64, d: Damage) {
    let [a, b, c] = d.effects;
    api::fire(
        lua,
        None,
        side(
            d.caster == me,
            "SPELL_DAMAGE_EVENT_SELF",
            "SPELL_DAMAGE_EVENT_OTHER",
        ),
        vec![
            guid(d.target),
            guid(d.caster),
            int(d.spell),
            int(d.amount),
            V::Str(format!("{},{},{}", d.absorb, d.blocked, d.resist)),
            int(d.hit_info),
            int(d.school),
            V::Str(format!("{a},{b},{c},{}", d.aura)),
        ],
    );
}

/// The aura effects `doesSpellApplyAura` knows: APPLY_AURA and the area auras (party, pet, friend,
/// enemy, raid).
const AURA_EFFECTS: [u32; 6] = [6, 35, 119, 128, 129, 132];
const SPELL_ATTR_EX_TOGGLE_FARSIGHT: u32 = 0x2000;
const TARGET_NONE: u32 = 0;
const TARGET_UNIT_CASTER: u32 = 1;

/// `TriggerAuraCastEvent`'s targets for one effect: the caster for a caster target; one event with
/// no target (0) when nothing was hit or the effect names none; the first hit for a single-unit
/// target; every hit but the caster for an enemy area; else every hit.
fn aura_cast_targets(caster: u64, hits: &[u64], a: u32, b: u32) -> Vec<u64> {
    let single = (2..=6).contains(&a) || (11..=14).contains(&a) || matches!(a, 21 | 25 | 27);
    let enemy_area = |t: u32| matches!(t, 15 | 16 | 24 | 28 | 36 | 54);
    if a == TARGET_UNIT_CASTER {
        vec![caster]
    } else if hits.is_empty() || a == TARGET_NONE {
        vec![0]
    } else if single {
        vec![hits[0]]
    } else if enemy_area(a) || enemy_area(b) {
        hits.iter().copied().filter(|t| *t != caster).collect()
    } else {
        hits.to_vec()
    }
}

/// `Spell_C_SpellFailedHook`'s SPELL_FAILED_SELF arguments, `None` for what it leaves out: a fake
/// failure (DONT_REPORT), Auto Shot's, and Arcane Surge's CANT_DO_THAT_YET after each success.
pub(crate) fn failed_self(spell_id: u32, reason: u8, by_server: bool) -> Option<Vec<V>> {
    const CANT_DO_THAT_YET: u8 = 0x12;
    const DONT_REPORT: u8 = 0x17;
    if reason == DONT_REPORT
        || spell_id == 75
        || (reason == CANT_DO_THAT_YET && (51933..=51936).contains(&spell_id))
    {
        return None;
    }
    Some(vec![int(spell_id), int(reason), int(i64::from(by_server))])
}

#[allow(clippy::too_many_arguments)]
fn heal(
    lua: &benilla_pfui::Lua,
    me: u64,
    target: u64,
    caster: u64,
    spell: u32,
    amount: u32,
    crit: bool,
    periodic: bool,
) {
    let args = vec![
        guid(target),
        guid(caster),
        int(spell),
        int(amount),
        int(i64::from(crit)),
        int(i64::from(periodic)),
    ];
    api::fire(
        lua,
        Some("NP_EnableSpellHealEvents"),
        if caster == me {
            "SPELL_HEAL_BY_SELF"
        } else {
            "SPELL_HEAL_BY_OTHER"
        },
        args.clone(),
    );
    if target == me {
        api::fire(
            lua,
            Some("NP_EnableSpellHealEvents"),
            "SPELL_HEAL_ON_SELF",
            args,
        );
    }
}

fn aura_edges(
    script: Option<NonSend<UiScript>>,
    objects: Query<(&crate::net::Guid, &crate::net::ObjectStore)>,
    spells: Option<Res<crate::ui_action::Spells>>,
    cooldowns: Res<crate::spell::Cooldowns>,
    clock: Res<crate::ui_script::UiClock>,
) {
    let Some(script) = script else { return };
    // A VM without Nampower's state keeps none of what follows.
    if !api::installed(script.lua()) {
        return;
    }
    let mut present = HashSet::new();
    let me = api::player(script.lua());
    let gcd_end = benilla_ui::script::pfui_host::casts::player_cast(script.lua())
        .and_then(|cast| {
            spells
                .as_ref()
                .and_then(|spells| spells.catalog.get(cast.spell_id))
        })
        .map_or(0.0, |spell| {
            cooldowns.pfui_gcd_end(spell.start_recovery_category, &clock)
        });
    api::set_gcd_end(script.lua(), gcd_end);
    for (guid, store) in &objects {
        if !store.is_unit() {
            continue;
        }
        present.insert(guid.0);
        api::auras_at(
            script.lua(),
            guid.0,
            store
                .0
                .unit_auras()
                .map(|a| api::Aura {
                    slot: a.slot,
                    spell: a.spell_id,
                    stacks: a.stacks,
                    level: a.level,
                    visible: spells
                        .as_ref()
                        .and_then(|s| s.catalog.get(a.spell_id))
                        .is_none_or(|d| !d.hidden_from_aura_bar() && !d.tracking_aura()),
                })
                .collect(),
            me,
        );
    }
    api::retain_units(script.lua(), &present);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `TriggerAuraCastEvent`'s target rules: the caster for TARGET_UNIT_CASTER, one nil-target
    /// event with no hits, the first hit for a single-unit target, every hit but the caster for an
    /// enemy area (either implicit target), every hit otherwise.
    #[test]
    fn aura_cast_targets_follow_nampowers_rules() {
        assert_eq!(aura_cast_targets(1, &[5, 6], 1, 0), vec![1]);
        assert_eq!(aura_cast_targets(1, &[], 6, 0), vec![0]);
        assert_eq!(aura_cast_targets(1, &[5], 0, 0), vec![0]);
        assert_eq!(aura_cast_targets(1, &[5, 6], 25, 0), vec![5]);
        assert_eq!(aura_cast_targets(1, &[1, 5, 6], 22, 15), vec![5, 6]);
        assert_eq!(aura_cast_targets(1, &[1, 5], 20, 0), vec![1, 5]);
        assert!(!AURA_EFFECTS.contains(&65), "65 is Health Funnel in 1.12");
    }

    /// SPELL_FAILED_SELF leaves out DONT_REPORT, Auto Shot and Arcane Surge's CANT_DO_THAT_YET.
    #[test]
    fn failed_self_drops_what_nampower_ignores() {
        assert!(failed_self(133, 0x17, true).is_none());
        assert!(failed_self(75, 0x0c, true).is_none());
        assert!(failed_self(51934, 0x12, false).is_none());
        assert!(failed_self(51934, 0x0c, false).is_some());
        assert!(matches!(
            failed_self(133, 0x0c, false).as_deref(),
            Some([V::Int(133), V::Int(12), V::Int(0)])
        ));
    }
}
