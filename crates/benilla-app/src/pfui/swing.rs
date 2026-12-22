//! Feed the extension's swing clock from the attack and spell packets, and announce its resets.
//!
//! What a reset reads of the world (the weapon speeds, the melee reach, the wind-up) is read as its
//! packet lands, where ClassicAPI reads it: a script getter answers nothing outside a script call,
//! and a haste change later in the frame must not reach an earlier swing.
//!
//! Follows ClassicAPI's `combat/Swing.cpp` (`OnPacket`, `OnSpellGo`, `OnWeaponSlotChanged`).

use crate::items::Items;
use crate::net::{FieldChanged, NetHandlerApp, Objects, SelfGuid};
use crate::query_cache::Ask;
use benilla_pfui::swing::{self, Speeds, Swing};
use benilla_protocol::{ItemInfo, ObjectFields, SessionEvent, SessionEventKind};
use benilla_ui::script::UiScript;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

/// `HITINFO_LEFTSWING`: the off hand swung.
const LEFT_SWING: u32 = 0x4;
/// `VICTIMSTATE_PARRY`.
const PARRY: u32 = 3;
/// Main hand, off hand and ranged, 0-based equipment slots, in [`Swing`]'s order.
const WEAPON_SLOTS: [(u8, Swing); 3] = [
    (15, Swing::MainHand),
    (16, Swing::OffHand),
    (17, Swing::Ranged),
];
/// A weapon's item class.
const ITEM_CLASS_WEAPON: u32 = 2;
/// `kDefaultUnarmedDelayMs`, vmangos `BASE_ATTACK_TIME`.
const UNARMED_MS: u32 = 2000;

/// What one packet does to the clock.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Swung { off_hand: bool },
    Parried,
    AttackStarted { in_reach: bool },
    AttackStopped,
    CastStarted(u32),
    CastWent { spell: u32, wind_up: f64 },
    Clear,
}

/// The steps since the last pass, each with the weapon speeds as its packet landed.
#[derive(Resource, Default)]
struct Steps(Vec<(Step, Speeds)>);

pub(super) fn register(app: &mut App) {
    app.init_resource::<Steps>();
    app.net_handler(SessionEventKind::AttackerState, receive);
    app.net_handler(SessionEventKind::AttackStart, receive);
    app.net_handler(SessionEventKind::AttackStop, receive);
    app.net_handler(SessionEventKind::SpellStart, receive);
    app.net_handler(SessionEventKind::SpellGo, receive);
    app.net_handler(SessionEventKind::Disconnected, receive);
    app.net_handler(SessionEventKind::LoggedOut, receive);
    app.add_systems(
        Update,
        feed.in_set(crate::ui_script::UiFeed)
            .after(crate::ui_unit::UnitFeed)
            .run_if(crate::ui_script::ingame_ui_up),
    );
}

/// A weapon slot's item: `None` for an empty slot, else its record once the client holds it.
type Worn<'a> = Option<Option<&'a ItemInfo>>;

/// The player's weapon speeds off its fields and what its weapon slots hold.
fn speeds<'a>(me: &ObjectFields, worn: impl Fn(u8) -> Worn<'a>) -> Speeds {
    let seconds = |ms: Option<u32>| f64::from(ms.unwrap_or(0)) / 1000.0;
    let [main, off, ranged] = WEAPON_SLOTS.map(|(slot, _)| worn(slot));
    let armed =
        |weapon: Worn| matches!(weapon, Some(Some(item)) if item.class == ITEM_CLASS_WEAPON);
    let (main_time, off_time) = (me.unit_base_attack_time(0), me.unit_base_attack_time(1));
    // `UnhastedWeaponDelayMs`: the weapon's own delay, the field's time while its record is
    // missing, a bare hand's otherwise.
    let unhasted = |weapon: Worn, live: Option<u32>| {
        let set = |ms: &u32| *ms > 0;
        let ms = weapon.and_then(|item| {
            item.map(|item| item.delay_ms)
                .filter(set)
                .or(live.filter(set))
        });
        seconds(Some(ms.unwrap_or(UNARMED_MS)))
    };
    Speeds {
        main: seconds(main_time),
        off: armed(off).then(|| seconds(off_time)),
        ranged: if armed(ranged) {
            seconds(me.unit_ranged_attack_time())
        } else {
            0.0
        },
        unhasted: [unhasted(main, main_time), unhasted(off, off_time)],
    }
}

/// The player's own speeds now; all zero with no player held.
fn own_speeds(objects: &Objects, items: Option<&Items>) -> Speeds {
    let Some(me) = objects.player_fields() else {
        return Speeds::default();
    };
    speeds(me, |slot| {
        let entry = objects.object(me.player_inv_slot(slot)?)?.object_entry()?;
        Some(items.and_then(|items| items.template(entry, 0, Ask::Read)))
    })
}

/// What a packet's step reads of the world.
#[derive(SystemParam)]
struct Facts<'w, 's> {
    me: Res<'w, SelfGuid>,
    objects: Objects<'w, 's>,
    items: Option<Res<'w, Items>>,
    positions: crate::pfui::unit_position::UnitPositionLive<'w, 's>,
    spells: Option<Res<'w, crate::ui_action::Spells>>,
    mods: Option<Res<'w, crate::spell::SpellModifiers>>,
    skill_lines: Option<Res<'w, crate::ui_spellbook::SkillLines>>,
    player: Query<'w, 's, &'static crate::net::ObjectStore, With<crate::net::SelfPlayer>>,
}

impl Facts<'_, '_> {
    /// `InMeleeRange`: the two combat reaches and the leeway on the ground plane, strictly inside.
    fn in_melee_reach(&self, me: u64, victim: u64) -> bool {
        let at = |guid| self.positions.in_view(guid).map(|(at, _)| at);
        let (Some(a), Some(b)) = (at(me), at(victim)) else {
            return false;
        };
        let (Some(mine), Some(theirs)) = (self.objects.store(me), self.objects.store(victim))
        else {
            return false;
        };
        let reach = crate::target::cursor_mode::melee_reach(theirs, mine);
        (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) < reach * reach
    }

    /// The spell's cast time as the engine's helper gives it (`0x6e3340`), in seconds.
    fn wind_up(&self, spell: u32) -> f64 {
        let (Some(spells), Some(mods)) = (self.spells.as_deref(), self.mods.as_deref()) else {
            return 0.0;
        };
        let Some(def) = spells.catalog.get(spell) else {
            return 0.0;
        };
        let me = self.player.single().ok();
        let skills = crate::spell::PlayerSkills {
            lines: self.skill_lines.as_deref().map(|s| &s.catalog),
            spells: Some(&spells.catalog),
            items: self.items.as_deref(),
        };
        let level = crate::spell::SpellLevel::Player { me, skills };
        f64::from(spells.cast_time_ms(def, me.map(|store| &store.0), level, mods)) / 1000.0
    }
}

fn receive(In(event): In<SessionEvent>, mut steps: ResMut<Steps>, facts: Facts) {
    // No player yet: no packet below can name one.
    let me = facts.me.0.filter(|guid| *guid != 0);
    let mine = |guid: u64| Some(guid) == me;
    let step = match event {
        SessionEvent::AttackerState(a) if mine(a.attacker) => Step::Swung {
            off_hand: a.hit_info & LEFT_SWING != 0,
        },
        SessionEvent::AttackerState(a) if mine(a.victim) && a.victim_state == PARRY => {
            Step::Parried
        }
        SessionEvent::AttackStart { attacker, victim } if mine(attacker) => Step::AttackStarted {
            in_reach: facts.in_melee_reach(attacker, victim),
        },
        SessionEvent::AttackStop { attacker, .. } if mine(attacker) => Step::AttackStopped,
        SessionEvent::SpellStart {
            caster, spell_id, ..
        } if mine(caster) => Step::CastStarted(spell_id),
        SessionEvent::SpellGo {
            caster, spell_id, ..
        } if mine(caster) => Step::CastWent {
            spell: spell_id,
            wind_up: facts.wind_up(spell_id),
        },
        SessionEvent::Disconnected { .. } | SessionEvent::LoggedOut => Step::Clear,
        _ => return,
    };
    let speeds = own_speeds(&facts.objects, facts.items.as_deref());
    steps.0.push((step, speeds));
}

/// The weapon slot an edge of the player's own fields changed.
fn weapon_slot(edge: &FieldChanged) -> Option<Swing> {
    let first = benilla_protocol::field::FIELD_PLAYER_INV_SLOT_HEAD;
    WEAPON_SLOTS.iter().find_map(|&(slot, swing)| {
        let at = first + 2 * u16::from(slot);
        (at..at + 2).contains(&edge.index).then_some(swing)
    })
}

fn feed(
    script: Option<NonSend<UiScript>>,
    mut steps: ResMut<Steps>,
    me: Res<SelfGuid>,
    objects: Objects,
    items: Option<Res<Items>>,
    mut edges: MessageReader<FieldChanged>,
) {
    let Some(script) = script else {
        steps.0.clear();
        edges.clear();
        return;
    };
    let lua = script.lua();
    for (step, speeds) in steps.0.drain(..) {
        match step {
            Step::Swung { off_hand } => swing::swung(lua, off_hand, &speeds),
            Step::Parried => swing::parried(lua, &speeds),
            Step::AttackStarted { in_reach } => swing::attack_started(lua, in_reach, &speeds),
            Step::AttackStopped => swing::attack_stopped(lua),
            Step::CastStarted(spell) => swing::cast_started(lua, spell),
            Step::CastWent { spell, wind_up } => swing::cast_went(lua, spell, wind_up, &speeds),
            Step::Clear => swing::clear(lua),
        }
    }
    // A slot's two halves move together: one reset per slot.
    let mut changed: Vec<Swing> = edges
        .read()
        .filter(|edge| Some(edge.guid) == me.0)
        .filter_map(weapon_slot)
        .collect();
    changed.dedup();
    let fighting = objects
        .player_fields()
        .is_some_and(|me| me.unit_flags() & crate::player::UNIT_FLAG_IN_COMBAT != 0);
    if fighting && !changed.is_empty() {
        let speeds = own_speeds(&objects, items.as_deref());
        for swing in changed {
            swing::weapon_changed(lua, swing, &speeds);
        }
    }
    swing::flush(lua);
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE_TIME: u16 = 126;
    const RANGED_TIME: u16 = 128;

    fn fields() -> ObjectFields {
        ObjectFields::from_pairs(&[
            (BASE_TIME, 2600),
            (BASE_TIME + 1, 2000),
            (RANGED_TIME, 2300),
        ])
        .into_created(benilla_protocol::messages::ObjectType::Player)
    }

    fn item(class: u32, delay_ms: u32) -> ItemInfo {
        ItemInfo {
            class,
            delay_ms,
            ..crate::items::test_template("Weapon")
        }
    }

    /// The server names 2 seconds for an empty hand: only a weapon there swings.
    #[test]
    fn a_hand_has_a_speed_only_while_it_holds_a_weapon() {
        let (staff, tome, bow) = (item(2, 3200), item(4, 0), item(2, 2500));
        let bare = speeds(&fields(), |_| None);
        assert_eq!((bare.main, bare.off, bare.ranged), (2.6, None, 0.0));
        assert_eq!(bare.unhasted, [2.0, 2.0]);

        let worn = [Some(&staff), Some(&tome), Some(&bow)];
        let caster = speeds(&fields(), |slot| Some(worn[usize::from(slot - 15)]));
        assert_eq!((caster.main, caster.off, caster.ranged), (2.6, None, 2.3));
        assert_eq!(caster.unhasted, [3.2, 2.0], "the staff's delay, unhasted");

        let dual = speeds(&fields(), |_| Some(Some(&bow)));
        assert_eq!(dual.off, Some(2.0));
        // A record on its way: the field's time stands in for the weapon's own.
        let unknown = speeds(&fields(), |_| Some(None));
        assert_eq!(unknown.unhasted, [2.6, 2.0]);
    }

    #[test]
    fn a_weapon_slots_field_names_its_hand() {
        let edge = |index| FieldChanged {
            at: crate::lanes::stamp(),
            entity: Entity::PLACEHOLDER,
            guid: 1,
            kind: benilla_protocol::messages::ObjectType::Player,
            index,
            old: 0,
            new: 1,
        };
        let first = benilla_protocol::field::FIELD_PLAYER_INV_SLOT_HEAD;
        assert_eq!(weapon_slot(&edge(first + 29)), None);
        assert_eq!(weapon_slot(&edge(first + 30)), Some(Swing::MainHand));
        assert_eq!(weapon_slot(&edge(first + 33)), Some(Swing::OffHand));
        assert_eq!(weapon_slot(&edge(first + 34)), Some(Swing::Ranged));
        assert_eq!(weapon_slot(&edge(first + 36)), None);
    }
}
