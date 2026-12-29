//! Far landmarks: the placed models and buildings large enough to stand on a far skyline (a
//! mountain's fortress, a giant tree, a lava fall), and the far copy drawn of each.
//!
//! A far copy is the model's own surfaces as the game's readers give them, in the pose the file
//! holds, merged into a few meshes. Its largest surfaces keep their textures; the many small ones
//! of a building become one mesh, each in its texture's mean colour, so a city is a dozen draws
//! and textures and not a hundred. It has no bones, ribbons or second texture stage: a tree does
//! not sway there. A model's fire and smoke are not of it: the client runs the file's own emitters
//! where they are large enough to show ([`EffectSize`]).

use std::collections::HashMap;
use std::sync::Mutex;

use benilla_formats::{
    m2_file_name, Doodad, ModelBlend, ParticleEmitterDef, RenderSubmesh, WmoInstance,
};

use crate::gate::{Gate, When};

/// A model placement is a landmark from this height, yards, its scale applied: the giant trees of
/// Felwood, Hyjal and Moonglade, Blackrock's lava falls. A forest's ordinary trees stay below it.
pub const LEAST_MODEL_HEIGHT: f32 = 150.0;

/// A building placement is a landmark from this height of its box, yards,
pub const LEAST_BUILDING_HEIGHT: f32 = 60.0;

/// or from this length of its box's longer side on the ground.
pub const LEAST_BUILDING_SPAN: f32 = 150.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// An M2, lit as the detailed doodads are.
    Model,
    /// A WMO, of which the groups under the open sky are drawn.
    Building,
}

/// One landmark of a map: which file, and where.
#[derive(Debug, Clone, PartialEq)]
pub struct Landmark {
    pub kind: Kind,
    /// The archive file, lowercase: a model's `.m2`, a building's root `.wmo`.
    pub file: String,
    /// WoW world coordinates, as the placement has them.
    pub position: [f32; 3],
    /// Euler degrees, the placement's.
    pub rotation: [f32; 3],
    pub scale: f32,
    /// Whether a model stands on shadowed ground, where the detailed world lights it at half the
    /// sun (`benilla_formats::mcsh_shadowed_at`). `None` from a tile that does not hold its
    /// origin, and for a building.
    pub shaded: Option<bool>,
}

/// A landmark's identity: its file and its place to the yard.
pub type Key = (String, [i32; 3]);

impl Landmark {
    /// One landmark, however many tiles list it and under whatever id. Turtle's re-saved tiles
    /// list a neighbour's models a second time under a new id, so the id cannot tell.
    pub fn key(&self) -> Key {
        (self.file.clone(), self.position.map(|v| v.round() as i32))
    }
}

/// Model heights by file, shared by the threads that read tiles: a model is measured once.
#[derive(Default)]
pub struct Heights(Mutex<HashMap<String, Option<f32>>>);

impl Heights {
    /// The height of `file`, measured by `measure` when it is met first. `None` stands for a file
    /// that could not be read.
    pub fn of(&self, file: &str, measure: impl FnOnce() -> Option<f32>) -> Option<f32> {
        let known = |heights: &Self| {
            heights
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(file)
                .copied()
        };
        if let Some(height) = known(self) {
            return height;
        }
        // Measured outside the lock: two threads may both read a file new to them.
        let height = measure();
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(file.to_string(), height);
        height
    }
}

/// Whether a building whose placement box is `bounds` (`(min, max)`, WoW world) is a landmark.
pub fn building_is_landmark(bounds: [[f32; 3]; 2]) -> bool {
    let [min, max] = bounds;
    let span = (max[0] - min[0]).max(max[1] - min[1]);
    max[2] - min[2] >= LEAST_BUILDING_HEIGHT || span >= LEAST_BUILDING_SPAN
}

/// The landmarks among a tile's placements; `height` answers a model file's authored height and
/// `shaded` whether a position on the tile lies in its baked shadow.
pub fn of_tile(
    doodads: &[Doodad],
    wmos: &[WmoInstance],
    height: &mut dyn FnMut(&str) -> Option<f32>,
    shaded: &mut dyn FnMut([f32; 3]) -> Option<bool>,
) -> Vec<Landmark> {
    let mut out: Vec<Landmark> = Vec::new();
    let mut add = |landmark: Landmark| {
        let key = landmark.key();
        if !out.iter().any(|have| have.key() == key) {
            out.push(landmark);
        }
    };
    for d in doodads {
        let Some(file) = m2_file_name(&d.model) else {
            continue;
        };
        if height(&file).is_some_and(|h| h * d.scale >= LEAST_MODEL_HEIGHT) {
            add(Landmark {
                kind: Kind::Model,
                file,
                position: d.position,
                rotation: d.rotation,
                scale: d.scale,
                shaded: shaded(d.position),
            });
        }
    }
    for w in wmos {
        if !w.model.is_empty() && building_is_landmark(w.bounds) {
            add(Landmark {
                kind: Kind::Building,
                file: w.model.to_ascii_lowercase(),
                position: w.position,
                rotation: w.rotation,
                scale: 1.0,
                shaded: None,
            });
        }
    }
    out
}

/// How a part's texels reach the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Blend {
    Opaque,
    /// Opaque where the texel's alpha passes the reference's test.
    Cutout,
    Alpha,
    /// Added to the frame: glow.
    Add,
}

/// The opaque surfaces that keep their texture in a far copy: the largest few,
pub const TEXTURED_PARTS: usize = 3;

/// each from this share of the copy's opaque area,
pub const LEAST_TEXTURED_SHARE: f32 = 0.1;

/// and of a building, whose walls and roofs are many textures and none a tenth of a city, up to
/// this many surfaces
pub const TEXTURED_BUILDING_PARTS: usize = 12;

/// of this many square yards or more. The rest are drawn flat.
pub const LEAST_TEXTURED_AREA: f32 = 1500.0;

/// A part that is cut out, blended or added is left out below this share of the copy's area: a
/// railing, a window's glow.
pub const LEAST_SHAPED_SHARE: f32 = 0.03;

/// A model's fire, smoke or spray burns past the wall when its largest particle is this many yards
/// across half: the Blasted Lands' lightning, a mountain's lava fountain. A lamp's flame, falling
/// leaves and a brook's spray stay below it.
pub const LEAST_EFFECT: f32 = 4.0;

/// How large the particles of a model's effects grow, half their width in yards.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EffectSize {
    /// The largest of those a placement's scale does not reach,
    fixed: f32,
    /// and of those that grow with it.
    scaled: f32,
}

impl EffectSize {
    /// What one emitter draws. One without a picture of its own, or that never emits, has no size.
    pub fn of(def: &ParticleEmitterDef) -> Self {
        let draws = def.texture.is_some()
            && def.geometry_model.is_none()
            && def.params.peak_lifespan() > 0.0
            && def.timing.peak_rate() > 0.0;
        if !draws {
            return Self::default();
        }
        let size = def.over_life.scale.into_iter().fold(0.0, f32::max);
        if def.scale_size_by_instance() {
            Self {
                fixed: 0.0,
                scaled: size,
            }
        } else {
            Self {
                fixed: size,
                scaled: 0.0,
            }
        }
    }

    /// The largest of a model's emitters.
    pub fn largest<'a>(defs: impl IntoIterator<Item = &'a ParticleEmitterDef>) -> Self {
        defs.into_iter()
            .map(Self::of)
            .fold(Self::default(), |a, b| Self {
                fixed: a.fixed.max(b.fixed),
                scaled: a.scaled.max(b.scaled),
            })
    }

    /// The size on a placement of `scale`, yards.
    pub fn at(self, scale: f32) -> f32 {
        self.fixed.max(self.scaled * scale)
    }

    /// Whether it shows from afar on a placement of `scale`.
    pub fn shows(self, scale: f32) -> bool {
        self.at(scale) >= LEAST_EFFECT
    }
}

/// What the client draws of a landmark's file past the wall.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FarCopy {
    pub parts: Vec<Part>,
    /// The file's own effects, which the client runs itself.
    pub effect: EffectSize,
    /// The gate that decides which of the parts not drawn [`When::Always`] are.
    pub gate: Option<Gate>,
    /// A tree's card, which stands for the copy far off ([`crate::card`]).
    pub card: Option<crate::card::Card>,
}

/// What a far copy needs of a texture beyond its picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Texel {
    /// Its mean colour, 0 to 1 as stored.
    pub mean: [f32; 3],
    /// The mean colour of what its alpha takes away, each texel by how much of it: what a level
    /// far down the mip chain mixes into a leaf's colour.
    pub cut: [u8; 3],
}

/// What the triangles of one part share.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Draw {
    /// The texture's archive path, lowercase. `None` for the flat part, whose surfaces are each
    /// in their texture's mean colour ([`Part::flat`]).
    pub texture: Option<String>,
    /// Whether the texture repeats along U and along V; a card's border must not.
    pub wrap: (bool, bool),
    pub blend: Blend,
    pub two_sided: bool,
    /// Drawn at its texel's own brightness, as fire is.
    pub unlit: bool,
    /// A cutout part's [`Texel::cut`].
    pub cut: [u8; 3],
}

/// One draw of a far copy, in WoW model space.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub draw: Draw,
    pub when: When,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    /// Empty for a flat part.
    pub uvs: Vec<[f32; 2]>,
    /// The file's vertex colour, which modulates the light; white where it has none.
    pub colors: Vec<[f32; 4]>,
    /// A flat part's colour at each vertex, its surface's [`Texel::mean`]; empty for a textured
    /// part.
    pub flat: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

impl Part {
    fn of(draw: Draw) -> Self {
        Self {
            draw,
            when: When::Always,
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
            colors: Vec::new(),
            flat: Vec::new(),
            indices: Vec::new(),
        }
    }

    /// The surface of its triangles, square yards of the model.
    fn area(&self) -> f32 {
        let at = |i: u32| self.positions[i as usize];
        self.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|tri| {
                let (a, b, c) = (at(tri[0]), at(tri[1]), at(tri[2]));
                let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
                let cross = [
                    u[1] * v[2] - u[2] * v[1],
                    u[2] * v[0] - u[0] * v[2],
                    u[0] * v[1] - u[1] * v[0],
                ];
                0.5 * (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt()
            })
            .sum()
    }
}

/// The draw a batch gets in a far copy, or `None` for one a far copy leaves out.
fn draw_of(kind: Kind, sub: &RenderSubmesh) -> Option<Draw> {
    // A card on a billboard bone turns with the camera each frame, a batch that ignores depth is
    // an overlay, and the two multiplying blends are sheens over a batch already drawn.
    let left_out = sub.billboard.is_some()
        || sub.welded_billboard
        || sub.no_depth_test
        || matches!(sub.blend, ModelBlend::Mod | ModelBlend::Mod2x)
        // Rooms are seen from inside.
        || (kind == Kind::Building && sub.interior);
    if left_out || sub.indices.is_empty() {
        return None;
    }
    // A batch without a file texture is a creature's skin slot.
    let texture = sub.texture.as_ref()?.to_ascii_lowercase();
    Some(Draw {
        texture: Some(texture),
        // A building's textures all repeat, as the detailed buildings load them.
        wrap: match kind {
            Kind::Model => (sub.wrap_x, sub.wrap_y),
            Kind::Building => (true, true),
        },
        blend: match sub.blend {
            _ if sub.additive => Blend::Add,
            ModelBlend::Opaque => Blend::Opaque,
            ModelBlend::AlphaTest => Blend::Cutout,
            _ => Blend::Alpha,
        },
        two_sided: sub.two_sided,
        unlit: sub.emissive,
        cut: [0; 3],
    })
}

/// A far copy of a model or building from its render batches: its largest opaque surfaces each
/// with their texture, the other opaque ones together in their textures' mean colours, and the
/// cut-out, blended and added parts that are large enough to show. `texel` answers what a texture
/// file holds; a surface whose texture it cannot read keeps the texture.
pub fn far_copy(
    kind: Kind,
    batches: &[RenderSubmesh],
    texel: &mut dyn FnMut(&str) -> Option<Texel>,
) -> Vec<Part> {
    let mut parts = textured_parts(kind, batches);
    let areas: Vec<f32> = parts.iter().map(Part::area).collect();
    let whole: f32 = areas.iter().sum();
    let opaque = |p: &Part| p.draw.blend == Blend::Opaque;
    let opaque_area: f32 = parts
        .iter()
        .zip(&areas)
        .filter(|&(p, _)| opaque(p))
        .map(|(_, a)| a)
        .sum();
    // The opaque parts that keep their texture: the largest, each a fair share of the copy.
    let mut by_area: Vec<usize> = (0..parts.len()).filter(|&i| opaque(&parts[i])).collect();
    by_area.sort_by(|&a, &b| areas[b].total_cmp(&areas[a]));
    let keeps = |rank: usize, area: f32| {
        (rank < TEXTURED_PARTS && area >= LEAST_TEXTURED_SHARE * opaque_area)
            || (kind == Kind::Building
                && rank < TEXTURED_BUILDING_PARTS
                && area >= LEAST_TEXTURED_AREA)
    };
    let textured: Vec<usize> = by_area
        .into_iter()
        .enumerate()
        .filter(|&(rank, i)| keeps(rank, areas[i]))
        .map(|(_, i)| i)
        .collect();

    let mut out: Vec<Part> = Vec::new();
    let mut flats: Vec<Part> = Vec::new();
    for (i, mut part) in parts.drain(..).enumerate() {
        let name = part.draw.texture.clone().unwrap_or_default();
        if !opaque(&part) {
            if areas[i] >= LEAST_SHAPED_SHARE * whole {
                if part.draw.blend == Blend::Cutout {
                    part.draw.cut = texel(&name).map_or([0; 3], |t| t.cut);
                }
                out.push(part);
            }
            continue;
        }
        let mean = if textured.contains(&i) {
            None
        } else {
            texel(&name).map(|t| t.mean)
        };
        let Some(mean) = mean else {
            out.push(part);
            continue;
        };
        let draw = Draw {
            texture: None,
            wrap: (true, true),
            cut: [0; 3],
            ..part.draw
        };
        let flat = match flats.iter_mut().find(|p| p.draw == draw) {
            Some(flat) => flat,
            None => {
                flats.push(Part::of(draw));
                flats.last_mut().expect("just pushed")
            }
        };
        let base = flat.positions.len() as u32;
        flat.flat
            .resize(flat.flat.len() + part.positions.len(), mean);
        flat.positions.append(&mut part.positions);
        flat.normals.append(&mut part.normals);
        flat.colors.append(&mut part.colors);
        flat.indices.extend(part.indices.iter().map(|i| base + i));
    }
    out.append(&mut flats);
    out
}

/// A model's or building's batches as one part per texture and draw state, without those a far
/// copy leaves out.
fn textured_parts(kind: Kind, batches: &[RenderSubmesh]) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    for sub in batches {
        let Some(draw) = draw_of(kind, sub) else {
            continue;
        };
        let n = sub.positions.len();
        let part = match parts.iter_mut().find(|p| p.draw == draw) {
            Some(part) => part,
            None => {
                parts.push(Part::of(draw));
                parts.last_mut().expect("just pushed")
            }
        };
        let base = part.positions.len() as u32;
        part.positions.extend_from_slice(&sub.positions);
        if sub.normals.len() == n {
            part.normals.extend_from_slice(&sub.normals);
        } else {
            part.normals
                .extend(face_normals(&sub.positions, &sub.indices));
        }
        if sub.uvs.len() == n {
            part.uvs.extend_from_slice(&sub.uvs);
        } else {
            part.uvs.resize(part.uvs.len() + n, [0.0; 2]);
        }
        if sub.vertex_colors.len() == n {
            part.colors.extend_from_slice(&sub.vertex_colors);
        } else {
            part.colors.resize(part.colors.len() + n, [1.0; 4]);
        }
        // A triangle with an index past the batch's vertices is left out whole.
        for tri in sub.indices.as_chunks::<3>().0 {
            if tri.iter().all(|&i| (i as usize) < n) {
                part.indices.extend(tri.iter().map(|i| base + i));
            }
        }
    }
    parts.retain(|p| !p.indices.is_empty());
    parts
}

/// A normal per vertex for a batch that has none: the mean of its triangles' faces.
fn face_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut sum = vec![[0.0f32; 3]; positions.len()];
    let at = |i: u32| positions.get(i as usize).copied();
    for tri in indices.as_chunks::<3>().0 {
        let (Some(a), Some(b), Some(c)) = (at(tri[0]), at(tri[1]), at(tri[2])) else {
            continue;
        };
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let face = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        for &i in tri {
            for (s, f) in sum[i as usize].iter_mut().zip(face) {
                *s += f;
            }
        }
    }
    sum.into_iter()
        .map(|n| {
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            if len > 0.0 {
                n.map(|v| v / len)
            } else {
                [0.0, 0.0, 1.0]
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doodad(model: &str, position: [f32; 3], scale: f32, unique_id: u32) -> Doodad {
        Doodad {
            model: model.to_string(),
            position,
            rotation: [0.0; 3],
            scale,
            unique_id,
        }
    }

    fn building(model: &str, min: [f32; 3], max: [f32; 3]) -> WmoInstance {
        WmoInstance {
            model: model.to_string(),
            position: min,
            rotation: [0.0; 3],
            unique_id: 7,
            doodad_set: 0,
            name_set: 0,
            bounds: [min, max],
        }
    }

    /// A giant is a landmark by its scaled height; a tree of a forest is not.
    #[test]
    fn a_model_is_a_landmark_by_its_scaled_height() {
        let doodads = [
            doodad("World\\Giant.MDX", [10.0, 20.0, 30.0], 1.0, 1),
            doodad("World\\Giant.mdx", [500.0, 20.0, 30.0], 0.5, 2),
            doodad("World\\Pine.m2", [0.0; 3], 1.0, 3),
            doodad("World\\Pine.m2", [900.0, 0.0, 0.0], 4.0, 4),
            doodad("World\\Gone.m2", [0.0; 3], 9.0, 5),
            doodad("no extension", [0.0; 3], 9.0, 6),
        ];
        let mut height = |file: &str| match file {
            "world\\giant.m2" => Some(266.0),
            "world\\pine.m2" => Some(40.0),
            _ => None,
        };
        let mut shaded = |at: [f32; 3]| (at[0] < 800.0).then_some(at[0] > 100.0);
        let found = of_tile(&doodads, &[], &mut height, &mut shaded);
        let named: Vec<(&str, f32)> = found.iter().map(|l| (l.file.as_str(), l.scale)).collect();
        assert_eq!(named, [("world\\giant.m2", 1.0), ("world\\pine.m2", 4.0)]);
        assert!(found.iter().all(|l| l.kind == Kind::Model));
        // The first stands on lit ground of this tile, the second on another tile's.
        assert_eq!(found[0].shaded, Some(false));
        assert_eq!(found[1].shaded, None);
    }

    /// Turtle's re-saved tiles list a neighbour's model again under another id, its scale one
    /// step off: the far view draws one.
    #[test]
    fn a_placement_listed_twice_is_one_landmark() {
        let doodads = [
            doodad("World\\Giant.mdx", [100.2, 50.0, 9.9], 1.07, 55170),
            doodad("World\\Giant.M2", [100.0, 50.1, 10.0], 1.071, 10508),
        ];
        let found = of_tile(&doodads, &[], &mut |_| Some(300.0), &mut |_| None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].key(), ("world\\giant.m2".into(), [100, 50, 10]));
    }

    #[test]
    fn a_building_is_a_landmark_by_its_height_or_its_span() {
        let tower = building("World\\Tower.wmo", [0.0, 0.0, 500.0], [30.0, 30.0, 582.0]);
        let wall = building("World\\Wall.WMO", [0.0, 0.0, 0.0], [20.0, 400.0, 30.0]);
        let inn = building("World\\Inn.wmo", [0.0, 0.0, 0.0], [40.0, 35.0, 25.0]);
        let found = of_tile(&[], &[tower, wall, inn], &mut |_| None, &mut |_| None);
        let files: Vec<&str> = found.iter().map(|l| l.file.as_str()).collect();
        assert_eq!(files, ["world\\tower.wmo", "world\\wall.wmo"]);
        assert!(found
            .iter()
            .all(|l| l.kind == Kind::Building && l.scale == 1.0));
    }

    #[test]
    fn a_model_is_measured_once() {
        let heights = Heights::default();
        let mut reads = 0;
        for _ in 0..3 {
            let h = heights.of("a.m2", || {
                reads += 1;
                Some(12.0)
            });
            assert_eq!(h, Some(12.0));
        }
        assert_eq!(heights.of("gone.m2", || None), None);
        assert_eq!(heights.of("gone.m2", || Some(1.0)), None);
        assert_eq!(reads, 1);
    }

    fn batch(texture: &str, z: f32) -> RenderSubmesh {
        RenderSubmesh {
            positions: vec![[0.0, 0.0, z], [1.0, 0.0, z], [0.0, 1.0, z]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            indices: vec![0, 1, 2],
            texture: Some(texture.to_string()),
            ..RenderSubmesh::default()
        }
    }

    /// A texture reader for the tests: every file is `mean` grey, cut to red.
    fn grey(mean: f32) -> impl FnMut(&str) -> Option<Texel> {
        move |_| {
            Some(Texel {
                mean: [mean; 3],
                cut: [200, 0, 0],
            })
        }
    }

    fn texture(part: &Part) -> &str {
        part.draw.texture.as_deref().unwrap_or("flat")
    }

    /// Batches of one texture and draw state are one draw; their indices follow their vertices.
    #[test]
    fn a_far_copy_has_one_part_per_texture_and_draw_state() {
        let leaves = RenderSubmesh {
            blend: ModelBlend::AlphaTest,
            two_sided: true,
            ..batch("Tree\\Leaf.blp", 2.0)
        };
        let batches = [
            batch("Tree\\Bark.blp", 0.0),
            leaves,
            batch("TREE\\BARK.BLP", 1.0),
        ];
        let parts = far_copy(Kind::Model, &batches, &mut grey(0.5));
        assert_eq!(parts.len(), 2);
        let bark = &parts[0];
        assert_eq!(texture(bark), "tree\\bark.blp");
        assert_eq!(bark.draw.blend, Blend::Opaque);
        assert_eq!(bark.positions.len(), 6);
        assert_eq!(bark.indices, [0, 1, 2, 3, 4, 5]);
        assert_eq!(bark.positions[3][2], 1.0);
        assert_eq!(bark.colors, vec![[1.0; 4]; 6]);
        assert!(bark.flat.is_empty());
        assert_eq!(parts[1].draw.blend, Blend::Cutout);
        assert!(parts[1].draw.two_sided);
        // A leaf card knows what its texture holds where the alpha cuts.
        assert_eq!(parts[1].draw.cut, [200, 0, 0]);
        assert_eq!(bark.draw.cut, [0; 3]);
    }

    /// A batch of `n` triangles of a unit's half each, one above the other.
    fn wall(texture: &str, n: usize) -> RenderSubmesh {
        let mut all = batch(texture, 0.0);
        for i in 1..n {
            let next = batch(texture, i as f32);
            let base = all.positions.len() as u32;
            all.positions.extend(next.positions);
            all.normals.extend(next.normals);
            all.uvs.extend(next.uvs);
            all.indices.extend(next.indices.iter().map(|i| base + i));
        }
        all
    }

    /// The largest surfaces keep their textures, the small ones share one mesh in their textures'
    /// mean colours.
    #[test]
    fn the_small_surfaces_of_a_far_copy_are_one_flat_part() {
        let trim = RenderSubmesh {
            vertex_colors: vec![[0.5, 0.5, 0.5, 1.0]; 3],
            ..batch("trim.blp", 9.0)
        };
        let batches = [
            wall("stone.blp", 10),
            batch("door.blp", 7.0),
            wall("roof.blp", 6),
            trim,
            wall("wood.blp", 4),
            wall("slate.blp", 3),
        ];
        let mut texel = |name: &str| {
            Some(Texel {
                mean: if name == "door.blp" {
                    [0.25; 3]
                } else {
                    [0.75; 3]
                },
                cut: [0; 3],
            })
        };
        let parts = far_copy(Kind::Building, &batches, &mut texel);
        let names: Vec<&str> = parts.iter().map(texture).collect();
        // Slate is the fourth largest; the door and the trim are under a tenth of the whole.
        assert_eq!(names, ["stone.blp", "roof.blp", "wood.blp", "flat"]);
        let flat = &parts[3];
        assert_eq!(flat.positions.len(), 15);
        assert_eq!(flat.flat[0], [0.25; 3]);
        assert_eq!(flat.flat[3], [0.75; 3]);
        assert_eq!(flat.colors[3], [0.5, 0.5, 0.5, 1.0]);
        assert_eq!(flat.indices, (0..15).collect::<Vec<u32>>());
        assert!(flat.uvs.is_empty());
        assert_eq!(flat.draw.blend, Blend::Opaque);

        // A texture that cannot be read stays its surface's own.
        let parts = far_copy(Kind::Building, &batches, &mut |_| None);
        assert_eq!(parts.len(), 6);
        assert!(parts.iter().all(|p| p.flat.is_empty()));
    }

    /// A city's walls are many textures, none a tenth of the whole: each large enough to show
    /// keeps its own, up to a dozen. A model's stay at three.
    #[test]
    fn a_city_keeps_every_wall_large_enough_to_show() {
        let street = |texture: &str, side: f32| {
            let mut wall = batch(texture, 0.0);
            for p in &mut wall.positions {
                *p = p.map(|v| v * side);
            }
            wall
        };
        // Walls of 1,800 square yards and one of 1,250, each half a square.
        let names: Vec<String> = (0..16).map(|i| format!("wall{i:02}.blp")).collect();
        let mut batches: Vec<RenderSubmesh> = names.iter().map(|n| street(n, 60.0)).collect();
        let parts = far_copy(Kind::Building, &batches, &mut grey(0.5));
        assert_eq!(parts.len(), TEXTURED_BUILDING_PARTS + 1);
        assert_eq!(texture(&parts[TEXTURED_BUILDING_PARTS]), "flat");
        // Of twelve surfaces the small one is flat, though it is among the dozen.
        batches.truncate(5);
        batches.push(street("gate.blp", 50.0));
        batches.extend(names[5..].iter().take(6).map(|n| street(n, 60.0)));
        let parts = far_copy(Kind::Building, &batches, &mut grey(0.5));
        let kept: Vec<&str> = parts.iter().map(texture).collect();
        assert_eq!(kept[..11], names[..11]);
        assert_eq!(kept[11..], ["flat"]);
        // No wall of twelve is a tenth of the copy, so a model keeps none.
        let parts = far_copy(Kind::Model, &batches, &mut grey(0.5));
        assert_eq!(parts.iter().map(texture).collect::<Vec<_>>(), ["flat"]);
    }

    /// A railing or a window's glow does not show from afar; a tree's crown does.
    #[test]
    fn a_small_shaped_part_is_left_out() {
        let cut = |texture: &str, n: usize| RenderSubmesh {
            blend: ModelBlend::AlphaTest,
            ..wall(texture, n)
        };
        let batches = [wall("stone.blp", 97), cut("rail.blp", 2), cut("ivy.blp", 4)];
        let parts = far_copy(Kind::Building, &batches, &mut grey(0.5));
        let names: Vec<&str> = parts.iter().map(texture).collect();
        assert_eq!(names, ["stone.blp", "ivy.blp"]);
    }

    /// What a far copy cannot show is left out: a card that turns with the camera, an overlay, a
    /// sheen, a creature's skin slot, and a building's rooms.
    #[test]
    fn a_far_copy_leaves_out_what_it_cannot_show() {
        let card = RenderSubmesh {
            welded_billboard: true,
            ..batch("a.blp", 0.0)
        };
        let overlay = RenderSubmesh {
            no_depth_test: true,
            ..batch("a.blp", 0.0)
        };
        let sheen = RenderSubmesh {
            blend: ModelBlend::Mod2x,
            ..batch("a.blp", 0.0)
        };
        let skin = RenderSubmesh {
            texture: None,
            ..batch("a.blp", 0.0)
        };
        let room = RenderSubmesh {
            interior: true,
            ..batch("room.blp", 0.0)
        };
        let glow = RenderSubmesh {
            blend: ModelBlend::Blend,
            additive: true,
            emissive: true,
            ..batch("glow.blp", 0.0)
        };
        let batches = [card, overlay, sheen, skin, room, glow];
        let model = far_copy(Kind::Model, &batches, &mut grey(0.5));
        let textures: Vec<&str> = model.iter().map(texture).collect();
        assert_eq!(textures, ["room.blp", "glow.blp"]);
        assert_eq!(model[1].draw.blend, Blend::Add);
        assert!(model[1].draw.unlit);
        let house = far_copy(Kind::Building, &batches, &mut grey(0.5));
        assert_eq!(house.len(), 1);
        assert_eq!(texture(&house[0]), "glow.blp");
    }

    /// A batch without normals is lit by its faces; one with a bad index keeps whole triangles.
    #[test]
    fn a_batch_without_normals_takes_its_faces() {
        let bare = RenderSubmesh {
            normals: Vec::new(),
            indices: vec![0, 1, 9, 0, 1, 2, 2],
            ..batch("a.blp", 0.0)
        };
        let parts = far_copy(Kind::Model, &[bare], &mut grey(0.5));
        assert_eq!(parts[0].normals, vec![[0.0, 0.0, 1.0]; 3]);
        assert_eq!(parts[0].indices, [0, 1, 2]);
    }
}
