//! A city's show piece. A building's room is drawn where one of its doorways shows it, and a few
//! rooms are made for that alone: doorways lead into them and none out. Each copies a part that
//! stands deeper in the city, larger and nearer, to look right through its doorway. Stormwind has
//! three such cathedrals, two for eyes inside the city and one for eyes on the road before its
//! gate; with all of them up at once it is a heap of broken spires.
//!
//! A far copy is seen from outside. It keeps the show piece behind a gate for the eyes that see
//! it through that gate, and the part it copies for all others.

use std::collections::HashSet;

use benilla_formats::{RenderSubmesh, WmoGroupHeader, WmoPortals};

/// A group of a building's outside.
const OUTSIDE: u32 = 0x8;

/// One group of a building.
pub struct Group {
    /// Its place in the building's list, by which doorways name it.
    pub number: u32,
    pub header: WmoGroupHeader,
    pub batches: Vec<RenderSubmesh>,
}

impl Group {
    /// The numbers, among a building's doorway records, of those that lead out of it.
    fn doorways(&self) -> std::ops::Range<usize> {
        let start = usize::from(self.header.portal_ref_start);
        start..start + usize::from(self.header.portal_ref_count)
    }

    fn textures(&self) -> HashSet<String> {
        let name = |b: &RenderSubmesh| b.texture.as_ref().map(|t| t.to_ascii_lowercase());
        self.batches.iter().filter_map(name).collect()
    }

    fn triangles(&self) -> usize {
        self.batches.iter().map(|b| b.indices.len() / 3).sum()
    }
}

/// When a part of a far copy is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum When {
    Always,
    /// For an eye the copy's [`Gate`] shows it to.
    Through,
    /// For every other eye.
    Otherwise,
}

/// The gate a show piece is seen through, in model space.
#[derive(Debug, Clone, PartialEq)]
pub struct Gate {
    /// Its corners, in order.
    frame: Vec<[f32; 3]>,
    /// The lowest and highest corner of the show piece's box.
    behind: [[f32; 3]; 2],
}

impl Gate {
    /// Whether an eye at `eye` sees any of the show piece's box through the gate, as the detailed
    /// building asks of a room behind a doorway.
    pub fn shows(&self, eye: [f32; 3]) -> bool {
        let [Some(&a), Some(&b), Some(&c)] = [0, 1, 2].map(|i| self.frame.get(i)) else {
            return false;
        };
        let count = self.frame.len();
        let mean = |axis: usize| self.frame.iter().map(|p| p[axis]).sum::<f32>() / count as f32;
        let centre = [mean(0), mean(1), mean(2)];
        let corners: [[f32; 3]; 8] =
            std::array::from_fn(|i| std::array::from_fn(|axis| self.behind[i >> axis & 1][axis]));
        // The eye stands on the gate's one side and the show piece on its other.
        let across = cross(sub(b, a), sub(c, a));
        let before = dot(across, sub(eye, centre));
        let behind = |p: &[f32; 3]| dot(across, sub(*p, centre)) * before < 0.0;
        // What it sees through the gate lies within the planes through it and the gate's edges.
        let within = |i: usize| {
            let from = self.frame[i];
            let edge = cross(sub(from, eye), sub(self.frame[(i + 1) % count], from));
            let inward = dot(edge, sub(centre, eye));
            corners
                .iter()
                .any(|p| dot(edge, sub(*p, eye)) * inward > 0.0)
        };
        corners.iter().any(behind) && (0..count).all(within)
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// When a far copy of `groups` draws each of them, `None` for never, and the gate that decides it.
pub fn cast(groups: &[Group], portals: &WmoPortals) -> (Vec<Option<When>>, Option<Gate>) {
    let leads_to = |doorway: usize, group: &Group| {
        portals
            .refs
            .get(doorway)
            .is_some_and(|d| u32::from(d.group) == group.number)
    };
    let stands_in: Vec<bool> = groups
        .iter()
        .map(|g| {
            g.header.flags & OUTSIDE == 0
                && g.header.portal_ref_count == 0
                && (0..portals.refs.len()).any(|d| leads_to(d, g))
        })
        .collect();
    let mut when: Vec<Option<When>> = stands_in
        .iter()
        .map(|stand_in| (!stand_in).then_some(When::Always))
        .collect();
    let show_piece = (0..groups.len()).filter(|&i| stands_in[i]).find_map(|i| {
        let doorway = groups
            .iter()
            .filter(|g| g.header.flags & OUTSIDE != 0)
            .flat_map(Group::doorways)
            .find(|&d| leads_to(d, &groups[i]))?;
        let info = portals
            .infos
            .get(usize::from(portals.refs[doorway].portal))?;
        let start = usize::from(info.start_vertex);
        let frame = portals
            .vertices
            .get(start..start + usize::from(info.count))?
            .to_vec();
        let header = &groups[i].header;
        let behind = [header.bbox_min, header.bbox_max];
        Some((i, Gate { frame, behind }))
    });
    let Some((show_piece, gate)) = show_piece else {
        return (when, None);
    };
    when[show_piece] = Some(When::Through);
    // It copies the part that has all of its textures: the smallest, as a whole city may too.
    let textures = groups[show_piece].textures();
    let copied = (0..groups.len())
        .filter(|&i| !stands_in[i] && textures.is_subset(&groups[i].textures()))
        .min_by_key(|&i| groups[i].triangles());
    if let Some(copied) = copied {
        when[copied] = Some(When::Otherwise);
    }
    (when, Some(gate))
}

#[cfg(test)]
mod tests {
    use super::*;
    use benilla_formats::{WmoPortalInfo, WmoPortalRef};

    /// Stormwind's gate and the cathedral behind it, as the building's file has them.
    fn stormwind() -> Gate {
        let (x, low, high) = (-126.0, 24.0, 135.0);
        Gate {
            frame: vec![
                [x, -81.0, low],
                [x, 98.0, low],
                [x, 98.0, high],
                [x, -81.0, high],
            ],
            behind: [[-263.0, -33.0, 35.0], [-157.0, 37.0, 171.0]],
        }
    }

    /// The show piece is for the eyes before its gate, near and far, that look through it.
    #[test]
    fn a_gate_shows_what_stands_behind_it() {
        let gate = stormwind();
        assert!(gate.shows([300.0, 0.0, 100.0]));
        assert!(gate.shows([5000.0, 500.0, 300.0]));
        assert!(gate.shows([1000.0, 1000.0, 200.0]));
        // Too far to its side, above it, and behind it.
        assert!(!gate.shows([0.0, 2000.0, 100.0]));
        assert!(!gate.shows([-100.0, 0.0, 900.0]));
        assert!(!gate.shows([-3000.0, 0.0, 100.0]));
        assert!(!gate.shows([-200.0, 2000.0, 100.0]));
        // The frame's direction of turn does not matter; a doorway without an area shows nothing.
        let turned = Gate {
            frame: gate.frame.iter().rev().copied().collect(),
            ..gate.clone()
        };
        assert!(turned.shows([300.0, 0.0, 100.0]) && !turned.shows([0.0, 2000.0, 100.0]));
        let line = Gate {
            frame: gate.frame[..2].to_vec(),
            ..gate
        };
        assert!(!line.shows([300.0, 0.0, 100.0]));
    }

    fn group(number: u32, flags: u32, doorways: std::ops::Range<u16>, textures: &[&str]) -> Group {
        let header = WmoGroupHeader {
            flags,
            portal_ref_start: doorways.start,
            portal_ref_count: doorways.end - doorways.start,
            bbox_min: [number as f32; 3],
            bbox_max: [number as f32 + 1.0; 3],
            area_table_id: 0,
            fog_indices: [0; 4],
            group_liquid: 0,
        };
        let batch = |texture: &&str| RenderSubmesh {
            texture: Some(texture.to_string()),
            indices: vec![0, 1, 2],
            ..RenderSubmesh::default()
        };
        Group {
            number,
            header,
            batches: textures.iter().map(batch).collect(),
        }
    }

    /// A city of walls, a street, a church, a copy of the church behind the gate and another for
    /// the street: the copy at the gate and the church take turns, the street's is left out.
    #[test]
    fn a_show_piece_and_the_part_it_copies_take_turns() {
        let groups = [
            group(
                0,
                0x8,
                0..2,
                &["wall.blp", "SPIRE.blp", "roof.blp", "gate.blp"],
            ),
            group(2, 0x40, 2..5, &["street.blp"]),
            group(3, 0x40, 5..6, &["spire.blp", "wall.blp", "carpet.blp"]),
            group(5, 0x40, 0..0, &["Spire.blp", "wall.blp"]),
            group(6, 0x40, 0..0, &["spire.blp"]),
            // A wall nothing names, and one the street's doorway does.
            group(7, 0x8, 0..0, &["wall.blp"]),
            group(8, 0x8, 0..0, &["wall.blp"]),
        ];
        let to = |portal: u16, group: u16| WmoPortalRef {
            portal,
            group,
            side: 1,
        };
        let square = [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 1.0, 1.0]];
        let portals = WmoPortals {
            vertices: [square, square.map(|p| p.map(|v| v + 9.0))].concat(),
            infos: vec![
                WmoPortalInfo {
                    start_vertex: 0,
                    count: 3,
                    plane: [0.0; 4],
                },
                WmoPortalInfo {
                    start_vertex: 3,
                    count: 3,
                    plane: [0.0; 4],
                },
            ],
            refs: vec![to(0, 2), to(1, 5), to(0, 3), to(0, 6), to(0, 8), to(0, 2)],
        };
        let (when, gate) = cast(&groups, &portals);
        let (always, never) = (Some(When::Always), None);
        assert_eq!(
            when,
            [
                always,
                always,
                Some(When::Otherwise),
                Some(When::Through),
                never,
                always,
                always
            ]
        );
        let gate = gate.expect("the outside's doorway to the copy");
        assert_eq!(gate.frame[0], [9.0; 3]);
        assert_eq!(gate.behind, [[5.0; 3], [6.0; 3]]);
        // Without the gate's doorway every copy is for eyes inside.
        let inside = WmoPortals {
            refs: vec![to(0, 2), to(0, 2), to(0, 3), to(0, 6), to(0, 5), to(0, 2)],
            ..portals
        };
        let (when, gate) = cast(&groups, &inside);
        assert_eq!(when[2..5], [always, never, never]);
        assert!(gate.is_none());
    }
}
