//! Reads map tiles off the patch chain and reduces them, for the client's far view and the picture
//! tool alike.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Context, Result};
use benilla_formats::{
    adt_to_tile_mesh, blp_bytes_to_native_chain, mcsh_shadowed_at, parse_m2_bounds,
    parse_m2_particle_emitters, parse_m2_render_submeshes, parse_wmo_root, wmo_group_header,
    wmo_group_submeshes, Chain, LiquidKind, TileMesh,
};

use crate::card::{self, Sheet};
use crate::colour::{self, MISSING};
use crate::gate::{self, Group, When};
use crate::landmark::{self, EffectSize, FarCopy, Heights, Kind, Landmark, Part, Texel};
use crate::ring::TileId;
use crate::{bake, FarTile, LayerPalette, Want};

/// One thread's reader: the archives, shared, and the ground textures it has met, each reduced
/// once to a few colours.
pub struct Baker {
    chain: Arc<Chain>,
    heights: Arc<Heights>,
    palettes: HashMap<String, LayerPalette>,
    sheets: Vec<(LiquidKind, [f32; 4])>,
    /// What the far copies' textures hold; `None` for one that could not be read.
    texels: HashMap<String, Option<Texel>>,
}

/// A building group with neither of these flags is a room (`groupFlags & 0x48`).
const UNDER_THE_SKY: u32 = 0x48;

impl Baker {
    pub fn new(chain: Arc<Chain>) -> Self {
        Self::sharing(chain, Arc::default())
    }

    /// A reader that shares the model heights other threads' readers have measured.
    pub fn sharing(chain: Arc<Chain>, heights: Arc<Heights>) -> Self {
        Self {
            chain,
            heights,
            palettes: HashMap::new(),
            sheets: Vec::new(),
            texels: HashMap::new(),
        }
    }

    /// The landmarks among a tile's placements. A model's height is its file's box, which its
    /// placement scales.
    fn landmarks(&self, tile: &TileMesh) -> Vec<Landmark> {
        let mut height = |file: &str| {
            self.heights.of(file, || {
                let bounds = parse_m2_bounds(&self.chain.read(file).ok()?).ok()?;
                Some(bounds.bbox_max[2] - bounds.bbox_min[2])
            })
        };
        let mut shaded = |at: [f32; 3]| mcsh_shadowed_at(&tile.chunks, at);
        landmark::of_tile(&tile.doodads, &tile.wmos, &mut height, &mut shaded)
    }

    /// The far copy of a landmark's file, [`Landmark::file`].
    pub fn far_copy(&mut self, kind: Kind, file: &str) -> Result<FarCopy> {
        let read = |path: &str| {
            self.chain
                .read(path)
                .with_context(|| format!("reading {path}"))
        };
        let mut copy = FarCopy::default();
        // What the copy is made of, by when it is drawn.
        let sets = match kind {
            Kind::Model => {
                let dir = file.rfind('\\').map_or("", |at| &file[..at]);
                let bytes = read(file)?;
                // A model with a broken emitter table keeps its body, as it does up close.
                copy.effect =
                    EffectSize::largest(&parse_m2_particle_emitters(&bytes).unwrap_or_default());
                let batches = parse_m2_render_submeshes(&bytes, dir, &[])
                    .with_context(|| format!("parsing {file}"))?;
                vec![(When::Always, batches)]
            }
            Kind::Building => {
                let root =
                    parse_wmo_root(&read(file)?).with_context(|| format!("parsing {file}"))?;
                let stem = file.strip_suffix(".wmo").unwrap_or(file);
                // A group that is missing or broken leaves a hole, as it does up close.
                let groups: Vec<Group> = (0..root.group_count())
                    .filter_map(|number| {
                        let bytes = self.chain.read(&format!("{stem}_{number:03}.wmo")).ok()?;
                        let header = wmo_group_header(&bytes)?;
                        (header.flags & UNDER_THE_SKY != 0).then(|| Group {
                            number,
                            header,
                            batches: wmo_group_submeshes(&bytes, &root).unwrap_or_default(),
                        })
                    })
                    .collect();
                let (when, gate) = gate::cast(&groups, root.portals());
                copy.gate = gate;
                let mut sets =
                    [When::Always, When::Through, When::Otherwise].map(|when| (when, Vec::new()));
                for (group, when) in groups.into_iter().zip(when) {
                    if let Some((_, set)) = sets.iter_mut().find(|(w, _)| Some(*w) == when) {
                        set.extend(group.batches);
                    }
                }
                Vec::from(sets)
            }
        };
        for (when, batches) in sets {
            let parts = landmark::far_copy(kind, &batches, &mut |name| self.texel(name));
            copy.parts
                .extend(parts.into_iter().map(|part| Part { when, ..part }));
        }
        if kind == Kind::Model {
            copy.card = card::card(&copy.parts, &mut |name| self.sheet_of(name));
        }
        Ok(copy)
    }

    /// A texture's picture for a card, at the level a card reads it.
    fn sheet_of(&self, name: &str) -> Option<Sheet> {
        let mut chain = blp_bytes_to_native_chain(&self.chain.read(name).ok()?).ok()?;
        let level = (0..chain.mips.len())
            .find(|&i| {
                let (w, h) = chain.mip_size(i as u32);
                w.max(h) <= card::SHEET_EDGE
            })
            .unwrap_or(chain.mips.len().checked_sub(1)?);
        let (width, height) = chain.mip_size(level as u32);
        let one = benilla_formats::BlpMipChain {
            width,
            height,
            texels: chain.texels,
            mips: vec![chain.mips.swap_remove(level)],
        }
        .into_rgba8();
        Some(Sheet {
            width: width as usize,
            height: height as usize,
            rgba: one.mips.into_iter().next()?,
        })
    }

    /// What a far copy's texture holds, read once.
    fn texel(&mut self, name: &str) -> Option<Texel> {
        if let Some(known) = self.texels.get(name) {
            return *known;
        }
        let read = || {
            let chain = blp_bytes_to_native_chain(&self.chain.read(name)?)?;
            anyhow::Ok(colour::texel(chain))
        };
        let texel = read().ok();
        self.texels.insert(name.to_string(), texel);
        texel
    }

    /// What `want` names of a tile of the map in directory `map`.
    pub fn tile(&mut self, map: &str, (col, row): TileId, want: Want) -> Result<FarTile> {
        let path = format!("World\\Maps\\{map}\\{map}_{col}_{row}.adt");
        let bytes = self
            .chain
            .read(&path)
            .with_context(|| format!("reading {path}"))?;
        let tile = adt_to_tile_mesh(&bytes).with_context(|| format!("parsing {path}"))?;
        // The shadow a landmark stands in is read off the tile's chunks, which `bake` uses up.
        let landmarks = want.landmarks.then(|| self.landmarks(&tile));
        let mut far = bake(tile, want, &mut |name| self.palette(name));
        far.landmarks = landmarks;
        Ok(far)
    }

    /// The mean texel, 0 to 1, of a liquid's animated sheet, read off its first frame; zero for a
    /// sheet that is not there.
    pub fn sheet(&mut self, kind: LiquidKind) -> [f32; 4] {
        if let Some((_, mean)) = self.sheets.iter().find(|(k, _)| *k == kind) {
            return *mean;
        }
        let stem = match kind {
            LiquidKind::Still => "river\\lake_a",
            LiquidKind::Rapids => "river\\fast_a",
            LiquidKind::Ocean => "ocean\\ocean_h",
            LiquidKind::Magma => "lava\\lava",
            LiquidKind::Slime => "slime\\slime",
        };
        let mean = self
            .chain
            .read(&format!("XTextures\\{stem}.1.blp"))
            .and_then(|bytes| blp_bytes_to_native_chain(&bytes))
            .map_or([0.0; 4], |chain| {
                let level = chain.into_rgba8().mips.swap_remove(0);
                let mut sum = [0u64; 4];
                for texel in level.as_chunks::<4>().0 {
                    for (s, v) in sum.iter_mut().zip(texel) {
                        *s += u64::from(*v);
                    }
                }
                sum.map(|s| s as f32 / (255.0 * (level.len() / 4).max(1) as f32))
            });
        self.sheets.push((kind, mean));
        mean
    }

    /// A ground texture's colours. The terrain prefers a texture's `_s` form, the same picture with
    /// a sheen mask in its alpha; one that is in neither form takes the terrain's own stand-in colour.
    fn palette(&mut self, name: &str) -> LayerPalette {
        let key = name.replace('/', "\\").to_ascii_lowercase();
        if let Some(p) = self.palettes.get(&key) {
            return p.clone();
        }
        let sheen = key
            .strip_suffix(".blp")
            .map(|stem| format!("{stem}_s.blp"))
            .unwrap_or_default();
        let read = |path: &str, matte: bool| {
            let chain = blp_bytes_to_native_chain(&self.chain.read(path)?)?;
            anyhow::Ok(LayerPalette::from_chain(chain, matte))
        };
        let palette = read(&sheen, false)
            .or_else(|_| read(&key, true))
            .unwrap_or_else(|_| LayerPalette::solid(MISSING));
        self.palettes.insert(key, palette.clone());
        palette
    }
}
