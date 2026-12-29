//! tortoise: the far view's data. 1.12 shows nothing past `farclip` but the `.wdl` hull in the flat
//! fog colour; this crate reduces a map tile's own terrain (its ADT) to what a tile needs when it
//! is drawn kilometres away: a few error-bounded meshes, one colour picture, one shading map and
//! its water, and the large models and buildings that stand on it ([`landmark`]). No Bevy;
//! [`Baker`] alone reads files, everything else takes them decoded.
//!
//! Axes are raw WoW world coordinates (+X north, +Y west, +Z up), as `benilla_formats` gives them;
//! a tile's rows run north to south and its columns west to east, as its ADT's do.

pub mod air;
pub mod baker;
pub mod card;
pub mod colour;
pub mod draw;
pub mod drift;
pub mod gate;
pub mod grain;
pub mod landmark;
pub mod lattice;
pub mod ring;
pub mod rtin;
pub mod shading;
pub mod water;

use benilla_formats::{Doodad, TileMesh, WmoInstance};

pub use baker::Baker;
pub use colour::{LayerPalette, Picture};
pub use landmark::Landmark;
pub use lattice::Lattice;
pub use rtin::{FarMesh, LEVEL_ERRORS};
pub use water::WaterQuad;

/// What to make of a tile. A tile already drawn asks for the part that changed alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Want {
    /// The mesh, by its index into [`LEVEL_ERRORS`].
    pub level: Option<usize>,
    /// The pictures, by the colour picture's edge in pixels, one of
    /// [`colour::PICTURE_SIZES`].
    pub picture: Option<usize>,
    pub water: bool,
    /// The tile's landmarks ([`landmark`]), which [`Baker::tile`] picks from its placements.
    pub landmarks: bool,
}

/// A tile's pictures.
pub struct Pictures {
    /// The ground's colour in gamma space, its sheen mask in the alpha.
    pub colour: Picture,
    /// What of the ground shines by itself, at the same size; `None` where nothing does.
    pub glow: Option<Picture>,
    /// The authored normals (see [`shading::bake`]), at half the colour picture's size.
    pub shading: Picture,
}

impl Pictures {
    /// The bytes of all of them.
    pub fn bytes(&self) -> usize {
        let glow = self.glow.as_ref().map_or(0, Picture::bytes);
        self.colour.bytes() + glow + self.shading.bytes()
    }
}

/// One map tile's far terrain.
pub struct FarTile {
    pub mesh: Option<FarMesh>,
    pub pictures: Option<Pictures>,
    pub water: Vec<WaterQuad>,
    /// The lowest and highest terrain height, yards.
    pub height_range: (f32, f32),
    /// The tile's model and building placements.
    pub doodads: Vec<Doodad>,
    pub wmos: Vec<WmoInstance>,
    /// The largest of them, its landmarks ([`landmark`]), when [`Baker::tile`] was asked for them.
    pub landmarks: Option<Vec<Landmark>>,
}

/// Reduces a parsed tile to what `want` names; `palette` answers a ground texture's colours by its
/// path.
pub fn bake(tile: TileMesh, want: Want, palette: &mut dyn FnMut(&str) -> LayerPalette) -> FarTile {
    let lattice = Lattice::from_chunks(&tile.chunks);
    let mesh = want
        .level
        .map(|level| rtin::mesh(&lattice, &rtin::error_map(&lattice), LEVEL_ERRORS[level]));
    let pictures = want.picture.map(|size| {
        let (colour, glow) = colour::bake(&tile.chunks, size, palette);
        Pictures {
            colour,
            glow,
            shading: shading::bake(&lattice, &tile.chunks, size / 2),
        }
    });
    let height_range = lattice
        .heights
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), &h| (lo.min(h), hi.max(h)));
    FarTile {
        mesh,
        pictures,
        water: if want.water {
            water::bake(&tile.chunks)
        } else {
            Vec::new()
        },
        height_range,
        doodads: tile.doodads,
        wmos: tile.wmos,
        landmarks: None,
    }
}
