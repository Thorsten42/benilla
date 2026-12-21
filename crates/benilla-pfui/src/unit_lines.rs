//! What each unit in view looks like, for replay tools: the movement file's unit lines. A
//! ClassicAPI extension. Each frame walks the units in view and writes the lines of a unit new to
//! view, or whose part changed since its last line, and `UNIT_GONE` for a unit no longer in view.
//! Position, facing and speeds ride along on `UNIT_INFO` but are not a change: the move lines
//! carry them. They are what places a unit that never moves.
//!
//! Lines (positions with two decimals, angles, speeds and scale with four):
//! - `UNIT_INFO,unitGUID,x,y,z,facing,walk,run,runBack,swim,swimBack,display,nativeDisplay,
//!   mountDisplay,scale,bytes1,bytes2,heldDisplay1..3,heldInfo1..6` when the unit is new or its
//!   look changed;
//! - `UNIT_NAME,unitGUID,"name"` when the client first has a name for it, or another one;
//! - `UNIT_STATE,unitGUID,targetGUID,ownerGUID,flags,level,faction,attackTargetGUID,dynamicFlags,
//!   reaction,selection,"ownerTitle"` when new or changed: the reaction (0 hated .. 7 exalted)
//!   and the selection colour's rung are the unit's toward the player;
//! - `UNIT_POWER,unitGUID,health,maxHealth,powerType,power,maxPower` when new or changed, the
//!   power of the unit's own type in stored units (rage in tenths), happiness as type 27;
//! - `UNIT_GONE,unitGUID` for a unit no longer in view.
//!
//! Follows ClassicAPI's `combatlog/UnitInfo.cpp`.

use std::collections::HashMap;

use crate::combat_file::{guid_part, quoted, Context};

/// A unit's `UNIT_INFO` fields apart from its place: what the client builds its model from.
#[derive(Clone, Copy, Debug, Default)]
pub struct Look {
    pub display: u32,
    pub native_display: u32,
    pub mount_display: u32,
    pub scale: f32,
    /// `UNIT_FIELD_BYTES_1` whole: stand state, loyalty, form, visibility.
    pub bytes1: u32,
    /// `UNIT_FIELD_BYTES_2` whole: sheath state and the rest.
    pub bytes2: u32,
    /// `UNIT_VIRTUAL_ITEM_SLOT_DISPLAY`, the three hands a creature holds.
    pub held_display: [u32; 3],
    /// `UNIT_VIRTUAL_ITEM_INFO`, two dwords a hand.
    pub held_info: [u32; 6],
}

/// Compared as the DLL compares it, word for word (`memcmp`): the scale by its bits.
impl PartialEq for Look {
    fn eq(&self, o: &Self) -> bool {
        self.display == o.display
            && self.native_display == o.native_display
            && self.mount_display == o.mount_display
            && self.scale.to_bits() == o.scale.to_bits()
            && self.bytes1 == o.bytes1
            && self.bytes2 == o.bytes2
            && self.held_display == o.held_display
            && self.held_info == o.held_info
    }
}

/// Where the unit stands and how fast it moves: written with its look, never a change.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub position: [f32; 3],
    pub facing: f32,
    /// Walk, run, run back, swim, swim back.
    pub speeds: [f32; 5],
}

/// A unit's `UNIT_STATE` fields.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub target: u64,
    pub owner: u64,
    /// The unit it swings at.
    pub attack_target: u64,
    pub flags: u32,
    pub level: u32,
    pub faction: u32,
    pub dynamic_flags: u32,
    /// The unit's reaction toward the player, 0 hated .. 7 exalted.
    pub reaction: u32,
    /// `UnitSelectionType` without the extended rungs ([`selection`]).
    pub selection: u32,
    /// The unit tooltip's owner line as the client words it, empty with no owner in sight.
    pub owner_title: String,
}

/// A unit's `UNIT_POWER` fields: health, and the power of its own type.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vitals {
    pub health: u32,
    pub max_health: u32,
    /// The 1.12 power slot (`UNIT_FIELD_BYTES_0` byte 3).
    pub power_type: u32,
    pub power: u32,
    pub max_power: u32,
}

/// One unit the walk found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unit {
    pub guid: u64,
    pub place: Place,
    pub look: Look,
    /// The name the client has for it, empty while it has none.
    pub name: String,
    pub state: State,
    pub vitals: Vitals,
}

/// What the player and a unit are to each other, for its selection rung.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Relation {
    pub player_controlled: bool,
    /// The unit's reaction toward the player, 0..7.
    pub reaction: u32,
    /// `CanAttack(unit, player)` and `CanAttack(player, unit)`.
    pub attacks_player: bool,
    pub attackable: bool,
    pub pvp: bool,
}

/// `UnitSelectionType(unit, false)` for a unit the client holds (`unit/SelectionColor.cpp`'s
/// ladder without the party, friend and dead rungs): a unit no player controls takes its
/// reaction's rung (0 and 1 hostile, 2 unfriendly, 3 neutral, 4 to 7 friendly); a
/// player-controlled one is 0 when each can attack the other, 4 when only it can attack the
/// player, 2 when only the player can attack it, else 3 when PvP-flagged and 4 when not.
pub fn selection(r: &Relation) -> u32 {
    const HOSTILE: u32 = 0;
    const UNFRIENDLY: u32 = 1;
    const NEUTRAL: u32 = 2;
    const FRIENDLY: u32 = 3;
    const PLAYER: u32 = 4;
    if !r.player_controlled {
        return match r.reaction & 7 {
            0 | 1 => HOSTILE,
            2 => UNFRIENDLY,
            3 => NEUTRAL,
            _ => FRIENDLY,
        };
    }
    if r.attacks_player {
        return if r.attackable { HOSTILE } else { PLAYER };
    }
    if r.attackable {
        return NEUTRAL;
    }
    if r.pvp {
        FRIENDLY
    } else {
        PLAYER
    }
}

/// `Unit::Power::TypeOfSlot`: the 1.12 slot's `Enum.PowerType`, happiness (slot 4) as 27.
fn power_type(slot: u32) -> u32 {
    if slot == 4 {
        27
    } else {
        slot
    }
}

fn fixed(line: &mut String, v: f32, decimals: usize) {
    line.push_str(&format!(",{v:.decimals$}"));
}

fn hex(line: &mut String, v: u32) {
    line.push_str(&format!(",0x{v:x}"));
}

fn unsigned(line: &mut String, v: u32) {
    line.push_str(&format!(",{v}"));
}

/// `UNIT_INFO`.
pub fn unit_info(guid: u64, place: &Place, look: &Look, cx: &mut Context) -> String {
    let mut line = String::from("UNIT_INFO");
    guid_part(&mut line, guid, cx);
    for v in place.position {
        fixed(&mut line, v, 2);
    }
    fixed(&mut line, place.facing, 4);
    for v in place.speeds {
        fixed(&mut line, v, 4);
    }
    unsigned(&mut line, look.display);
    unsigned(&mut line, look.native_display);
    unsigned(&mut line, look.mount_display);
    fixed(&mut line, look.scale, 4);
    hex(&mut line, look.bytes1);
    hex(&mut line, look.bytes2);
    for v in look.held_display {
        unsigned(&mut line, v);
    }
    for v in look.held_info {
        hex(&mut line, v);
    }
    line
}

/// `UNIT_NAME`.
pub fn unit_name(guid: u64, name: &str, cx: &mut Context) -> String {
    let mut line = String::from("UNIT_NAME");
    guid_part(&mut line, guid, cx);
    quoted(&mut line, Some(name));
    line
}

/// `UNIT_STATE`.
pub fn unit_state(guid: u64, s: &State, cx: &mut Context) -> String {
    let mut line = String::from("UNIT_STATE");
    guid_part(&mut line, guid, cx);
    guid_part(&mut line, s.target, cx);
    guid_part(&mut line, s.owner, cx);
    hex(&mut line, s.flags);
    unsigned(&mut line, s.level);
    unsigned(&mut line, s.faction);
    guid_part(&mut line, s.attack_target, cx);
    hex(&mut line, s.dynamic_flags);
    unsigned(&mut line, s.reaction);
    unsigned(&mut line, s.selection);
    quoted(&mut line, Some(&s.owner_title));
    line
}

/// `UNIT_POWER`.
pub fn unit_power(guid: u64, v: &Vitals, cx: &mut Context) -> String {
    let mut line = String::from("UNIT_POWER");
    guid_part(&mut line, guid, cx);
    for n in [
        v.health,
        v.max_health,
        power_type(v.power_type),
        v.power,
        v.max_power,
    ] {
        unsigned(&mut line, n);
    }
    line
}

/// `UNIT_GONE`.
pub fn unit_gone(guid: u64, cx: &mut Context) -> String {
    let mut line = String::from("UNIT_GONE");
    guid_part(&mut line, guid, cx);
    line
}

struct Seen {
    look: Look,
    name: String,
    state: State,
    vitals: Vitals,
    /// The last walk that found it.
    frame: u32,
}

/// The units the file has lines for, and the walks.
#[derive(Default)]
pub struct Units {
    seen: HashMap<u64, Seen>,
    frame: u32,
    /// The file's header count when `seen` was last emptied.
    generation: u32,
}

impl Units {
    /// The file closed: every unit is new to the next one.
    pub fn clear(&mut self) {
        self.seen.clear();
    }

    /// One frame's walk over `units`, the units in view, under the file's header count
    /// `generation`: a new header writes every unit again. The lines in order: each unit's as it
    /// comes, then `UNIT_GONE` for each unit no longer in view.
    pub fn walk(&mut self, generation: u32, units: &[Unit], cx: &mut Context) -> Vec<String> {
        if generation != self.generation {
            self.generation = generation;
            self.seen.clear();
        }
        self.frame = self.frame.wrapping_add(1);
        let frame = self.frame;
        let mut lines = Vec::new();
        for u in units {
            let added = !self.seen.contains_key(&u.guid);
            let seen = self.seen.entry(u.guid).or_insert_with(|| Seen {
                look: u.look,
                name: String::new(),
                state: u.state.clone(),
                vitals: u.vitals,
                frame,
            });
            seen.frame = frame;
            if added || seen.look != u.look {
                seen.look = u.look;
                lines.push(unit_info(u.guid, &u.place, &u.look, cx));
            }
            if !u.name.is_empty() && u.name != seen.name {
                seen.name = u.name.clone();
                lines.push(unit_name(u.guid, &u.name, cx));
            }
            if added || seen.state != u.state {
                seen.state = u.state.clone();
                lines.push(unit_state(u.guid, &u.state, cx));
            }
            if added || seen.vitals != u.vitals {
                seen.vitals = u.vitals;
                lines.push(unit_power(u.guid, &u.vitals, cx));
            }
        }
        let mut gone: Vec<u64> = self
            .seen
            .iter()
            .filter(|(_, s)| s.frame != frame)
            .map(|(g, _)| *g)
            .collect();
        gone.sort_unstable();
        for guid in gone {
            self.seen.remove(&guid);
            lines.push(unit_gone(guid, cx));
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WOLF: u64 = 0xF130_0000_0B6D_0012;
    const PLAYER: u64 = 0x10;

    fn with_cx<R>(f: impl FnOnce(&mut Context) -> R) -> R {
        let mut template = |_: u64, _| 2925u32;
        let aoe = |_: u32| false;
        let max_power = |_: u64, _: i64| 0;
        let mut cx = Context {
            map: 1,
            realm: "",
            template: &mut template,
            aoe: &aoe,
            max_power: &max_power,
            advanced: None,
        };
        f(&mut cx)
    }

    fn wolf() -> Unit {
        Unit {
            guid: WOLF,
            place: Place {
                position: [6400.5, 480.25, 9.0],
                facing: 1.5,
                speeds: [2.5, 7.0, 4.5, 4.722_222, 2.5],
            },
            look: Look {
                display: 11414,
                native_display: 11414,
                scale: 1.0,
                bytes2: 0x1000,
                held_display: [0, 0, 0],
                ..Look::default()
            },
            name: "Rabid Thistle Bear".into(),
            state: State {
                level: 12,
                faction: 44,
                flags: 0x8,
                reaction: 1,
                selection: 0,
                ..State::default()
            },
            vitals: Vitals {
                health: 200,
                max_health: 220,
                power_type: 0,
                ..Vitals::default()
            },
        }
    }

    #[test]
    fn a_unit_new_to_view_writes_its_look_name_state_and_power() {
        let lines = with_cx(|cx| Units::default().walk(1, &[wolf()], cx));
        assert_eq!(
            lines,
            [
                "UNIT_INFO,Creature-0-0-1-0-2925-00006D0012,6400.50,480.25,9.00,1.5000,2.5000,\
                 7.0000,4.5000,4.7222,2.5000,11414,11414,0,1.0000,0x0,0x1000,0,0,0,0x0,0x0,0x0,\
                 0x0,0x0,0x0",
                "UNIT_NAME,Creature-0-0-1-0-2925-00006D0012,\"Rabid Thistle Bear\"",
                "UNIT_STATE,Creature-0-0-1-0-2925-00006D0012,0000000000000000,0000000000000000,\
                 0x8,12,44,0000000000000000,0x0,1,0,\"\"",
                "UNIT_POWER,Creature-0-0-1-0-2925-00006D0012,200,220,0,0,0",
            ]
        );
    }

    #[test]
    fn only_a_changed_part_writes_again_and_a_move_writes_nothing() {
        with_cx(|cx| {
            let mut units = Units::default();
            let mut w = wolf();
            units.walk(1, &[w.clone()], cx);
            w.place.position[0] += 5.0;
            w.place.facing = 3.0;
            assert!(units.walk(1, &[w.clone()], cx).is_empty());
            w.vitals.health = 150;
            let lines = units.walk(1, &[w.clone()], cx);
            assert_eq!(lines.len(), 1);
            assert!(lines[0].starts_with("UNIT_POWER,") && lines[0].ends_with(",150,220,0,0,0"));
            w.look.mount_display = 2410;
            let lines = units.walk(1, &[w.clone()], cx);
            assert_eq!(lines.len(), 1);
            assert!(lines[0].starts_with("UNIT_INFO,"));
            assert!(lines[0].contains(",6405.50,480.25,9.00,3.0000,"));
        });
    }

    #[test]
    fn a_name_is_written_once_the_client_has_it_and_an_empty_one_never() {
        with_cx(|cx| {
            let mut units = Units::default();
            let mut w = wolf();
            w.name.clear();
            let lines = units.walk(1, &[w.clone()], cx);
            assert!(!lines.iter().any(|l| l.starts_with("UNIT_NAME")));
            w.name = "Rabid \"Thistle\" Bear".into();
            let lines = units.walk(1, &[w.clone()], cx);
            assert_eq!(
                lines,
                ["UNIT_NAME,Creature-0-0-1-0-2925-00006D0012,\"Rabid \\\"Thistle\\\" Bear\""]
            );
            w.name.clear();
            assert!(units.walk(1, &[w], cx).is_empty());
        });
    }

    #[test]
    fn a_unit_out_of_view_is_gone_and_a_new_header_writes_all_again() {
        with_cx(|cx| {
            let mut units = Units::default();
            let mut me = wolf();
            me.guid = PLAYER;
            units.walk(1, &[wolf(), me.clone()], cx);
            let lines = units.walk(1, &[me.clone()], cx);
            assert_eq!(lines, ["UNIT_GONE,Creature-0-0-1-0-2925-00006D0012"]);
            assert!(units.walk(1, &[me.clone()], cx).is_empty());
            let lines = units.walk(2, &[me], cx);
            assert_eq!(lines.len(), 4);
            assert!(lines[0].starts_with("UNIT_INFO,Player-0-00000010,"));
        });
    }

    #[test]
    fn happiness_writes_as_power_type_27() {
        let v = Vitals {
            health: 1,
            max_health: 2,
            power_type: 4,
            power: 600_000,
            max_power: 1_050_000,
        };
        let line = with_cx(|cx| unit_power(WOLF, &v, cx));
        assert!(line.ends_with(",1,2,27,600000,1050000"), "{line}");
    }

    #[test]
    fn the_selection_rung_follows_the_ladder() {
        let npc = |reaction| Relation {
            reaction,
            ..Relation::default()
        };
        let rungs: Vec<u32> = (0..8).map(|r| selection(&npc(r))).collect();
        assert_eq!(rungs, [0, 0, 1, 2, 3, 3, 3, 3]);
        let player = |attacks_player, attackable, pvp| Relation {
            player_controlled: true,
            reaction: 4,
            attacks_player,
            attackable,
            pvp,
        };
        assert_eq!(selection(&player(true, true, true)), 0);
        assert_eq!(selection(&player(true, false, false)), 4);
        assert_eq!(selection(&player(false, true, false)), 2);
        assert_eq!(selection(&player(false, false, true)), 3);
        assert_eq!(selection(&player(false, false, false)), 4);
    }
}
