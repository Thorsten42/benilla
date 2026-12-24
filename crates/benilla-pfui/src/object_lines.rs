//! The movement file's object lines: the game objects and the spells' ground areas in view.
//!
//! Follows ClassicAPI's `combatlog/ObjectInfo.cpp`. Each frame a walk over the objects in view
//! writes, for a game object new to view or changed since its last line, `GAMEOBJECT_INFO`:
//! `objectGUID, ownerGUID (GAMEOBJECT_CREATED_BY), display, type, state, flags (hex), x, y, z,
//! facing, rotation x4, scale, "name"`; for a dynamic object (a spell's ground area) new to view,
//! once, `DYNAMICOBJECT_INFO`: `objectGUID, casterGUID, spellID, bytes (hex), radius, x, y, z,
//! facing`; and `OBJECT_GONE` for one no longer in view. A game object's position changing alone
//! writes no line (a transport moves along its path); its look or its name does. The walk starts
//! over with each header of the file.

use std::collections::HashMap;

use crate::combat_file::{guid_part, quoted, Context};

/// Where an object stands: its position and facing.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Place {
    pub position: [f32; 3],
    pub facing: f32,
}

/// A game object's line fields apart from its place and name, compared as the DLL's `memcmp`
/// does: floats by their bits.
#[derive(Debug, Clone, Copy, Default)]
pub struct Look {
    pub owner: u64,
    pub display: u32,
    pub kind: u32,
    pub state: u32,
    pub flags: u32,
    pub rotation: [f32; 4],
    pub scale: f32,
}

impl PartialEq for Look {
    fn eq(&self, other: &Self) -> bool {
        self.owner == other.owner
            && self.display == other.display
            && self.kind == other.kind
            && self.state == other.state
            && self.flags == other.flags
            && self
                .rotation
                .iter()
                .zip(other.rotation)
                .all(|(a, b)| a.to_bits() == b.to_bits())
            && self.scale.to_bits() == other.scale.to_bits()
    }
}

/// A spell's ground area: its fields never change.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Area {
    pub caster: u64,
    pub spell: u32,
    pub bytes: u32,
    pub radius: f32,
}

/// What an object in view is.
#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    /// A game object, with its name from its record ("" until the record arrives).
    GameObject { look: Look, name: String },
    /// A dynamic object.
    Area(Area),
}

/// An object in view, as one walk reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Object {
    pub guid: u64,
    pub place: Place,
    pub body: Body,
}

fn fixed(line: &mut String, v: f32, decimals: usize) {
    line.push_str(&format!(",{v:.decimals$}"));
}

fn place(line: &mut String, place: &Place) {
    for v in place.position {
        fixed(line, v, 2);
    }
    fixed(line, place.facing, 4);
}

/// `GAMEOBJECT_INFO`.
pub fn game_object_info(
    guid: u64,
    at: &Place,
    look: &Look,
    name: &str,
    cx: &mut Context,
) -> String {
    let mut line = String::from("GAMEOBJECT_INFO");
    guid_part(&mut line, guid, cx);
    guid_part(&mut line, look.owner, cx);
    line.push_str(&format!(
        ",{},{},{},0x{:x}",
        look.display, look.kind, look.state, look.flags
    ));
    place(&mut line, at);
    for v in look.rotation {
        fixed(&mut line, v, 6);
    }
    fixed(&mut line, look.scale, 4);
    quoted(&mut line, Some(name));
    line
}

/// `DYNAMICOBJECT_INFO`.
pub fn dynamic_object_info(guid: u64, at: &Place, area: &Area, cx: &mut Context) -> String {
    let mut line = String::from("DYNAMICOBJECT_INFO");
    guid_part(&mut line, guid, cx);
    guid_part(&mut line, area.caster, cx);
    line.push_str(&format!(",{},0x{:x}", area.spell, area.bytes));
    fixed(&mut line, area.radius, 2);
    place(&mut line, at);
    line
}

/// `OBJECT_GONE`.
pub fn object_gone(guid: u64, cx: &mut Context) -> String {
    let mut line = String::from("OBJECT_GONE");
    guid_part(&mut line, guid, cx);
    line
}

struct Seen {
    /// The game object's look and name; a dynamic object keeps none.
    look: Option<(Look, String)>,
    /// The last walk that found it.
    frame: u32,
}

/// The objects the file has lines for, and the walks.
#[derive(Default)]
pub struct Objects {
    seen: HashMap<u64, Seen>,
    frame: u32,
    /// The file's header count when `seen` was last emptied.
    generation: u32,
}

impl Objects {
    /// The file closed: every object is new to the next one.
    pub fn clear(&mut self) {
        self.seen.clear();
        self.frame = 0;
        self.generation = 0;
    }

    /// One frame's walk over `objects`, the game and dynamic objects in view: their lines, then
    /// `OBJECT_GONE` for the ones no longer in view (by GUID; the DLL's map order is unordered).
    pub fn walk(&mut self, generation: u32, objects: &[Object], cx: &mut Context) -> Vec<String> {
        if generation != self.generation {
            self.generation = generation;
            self.seen.clear();
        }
        self.frame = self.frame.wrapping_add(1);
        let frame = self.frame;
        let mut lines = Vec::new();
        for o in objects {
            let added = !self.seen.contains_key(&o.guid);
            let seen = self
                .seen
                .entry(o.guid)
                .or_insert(Seen { look: None, frame });
            seen.frame = frame;
            match &o.body {
                Body::GameObject { look, name } => {
                    let changed = seen
                        .look
                        .as_ref()
                        .is_none_or(|(l, n)| l != look || n != name);
                    if added || changed {
                        seen.look = Some((*look, name.clone()));
                        lines.push(game_object_info(o.guid, &o.place, look, name, cx));
                    }
                }
                Body::Area(area) => {
                    if added {
                        lines.push(dynamic_object_info(o.guid, &o.place, area, cx));
                    }
                }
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
            lines.push(object_gone(guid, cx));
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHEST: u64 = 0xF110_0000_0000_0001 | (2843 << 24);
    const BLIZZARD: u64 = 0xF100_0000_0000_0042;
    const ME: u64 = 0x10;

    /// Runs `f` with a context on map 1 that reads each template off its GUID.
    fn with_cx<R>(f: impl FnOnce(&mut Context) -> R) -> R {
        let mut template = |guid: u64, _| crate::combat_file::packed_template(guid);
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

    fn chest(state: u32, name: &str) -> Object {
        Object {
            guid: CHEST,
            place: Place {
                position: [6420.5, 512.25, 8.0],
                facing: 1.5,
            },
            body: Body::GameObject {
                look: Look {
                    owner: 0,
                    display: 259,
                    kind: 3,
                    state,
                    flags: 0,
                    rotation: [0.0, 0.0, 0.68, 0.73],
                    scale: 1.0,
                },
                name: name.into(),
            },
        }
    }

    fn blizzard() -> Object {
        Object {
            guid: BLIZZARD,
            place: Place {
                position: [1.0, 2.0, 3.0],
                facing: 0.0,
            },
            body: Body::Area(Area {
                caster: ME,
                spell: 10,
                bytes: 0x1,
                radius: 8.0,
            }),
        }
    }

    #[test]
    fn a_game_object_line_carries_its_look_place_and_name() {
        let o = chest(1, "Battered Chest");
        let Body::GameObject { look, name } = &o.body else {
            unreachable!()
        };
        assert_eq!(
            with_cx(|c| game_object_info(o.guid, &o.place, look, name, c)),
            "GAMEOBJECT_INFO,GameObject-0-0-1-0-2843-0000000001,0000000000000000,259,3,1,0x0,\
             6420.50,512.25,8.00,1.5000,0.000000,0.000000,0.680000,0.730000,1.0000,\
             \"Battered Chest\""
        );
    }

    #[test]
    fn a_ground_area_line_carries_its_caster_spell_and_radius() {
        let o = blizzard();
        let Body::Area(area) = &o.body else {
            unreachable!()
        };
        assert_eq!(
            with_cx(|c| dynamic_object_info(o.guid, &o.place, area, c)),
            "DYNAMICOBJECT_INFO,F100000000000042,Player-0-00000010,10,0x1,8.00,1.00,2.00,3.00,\
             0.0000"
        );
    }

    #[test]
    fn a_walk_writes_new_and_changed_objects_and_the_gone() {
        with_cx(walk_steps);
    }

    fn walk_steps(c: &mut Context) {
        let mut walk = Objects::default();
        let first = walk.walk(1, &[chest(1, ""), blizzard()], c);
        assert_eq!(first.len(), 2);
        // Nothing changed: no lines, the area included.
        assert!(walk.walk(1, &[chest(1, ""), blizzard()], c).is_empty());
        // A moved chest alone writes nothing; its name arriving does, and so does its state.
        let mut moved = chest(1, "");
        moved.place.position[0] += 5.0;
        assert!(walk.walk(1, &[moved, blizzard()], c).is_empty());
        let named = walk.walk(1, &[chest(1, "Battered Chest"), blizzard()], c);
        assert_eq!(named.len(), 1);
        let opened = walk.walk(1, &[chest(0, "Battered Chest"), blizzard()], c);
        assert!(opened[0].contains(",259,3,0,0x0,"), "{opened:?}");
        // The area leaves view.
        let gone = walk.walk(1, &[chest(0, "Battered Chest")], c);
        assert_eq!(gone, vec!["OBJECT_GONE,F100000000000042".to_string()]);
        // A new header: everything again.
        assert_eq!(walk.walk(2, &[chest(0, "Battered Chest")], c).len(), 1);
    }
}
