//! Reads map tiles off the patch chain and reduces them, for the client's far view and the picture
//! tool alike.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Context, Result};
use benilla_formats::{adt_to_tile_mesh, blp_bytes_to_native_chain, Chain, LiquidKind};

use crate::colour::MISSING;
use crate::ring::TileId;
use crate::{bake, FarTile, LayerPalette, Want};

/// One thread's reader: the archives, shared, and the ground textures it has met, each reduced
/// once to a few colours.
pub struct Baker {
    chain: Arc<Chain>,
    palettes: HashMap<String, LayerPalette>,
    sheets: Vec<(LiquidKind, [f32; 4])>,
}

impl Baker {
    pub fn new(chain: Arc<Chain>) -> Self {
        Self {
            chain,
            palettes: HashMap::new(),
            sheets: Vec::new(),
        }
    }

    /// What `want` names of a tile of the map in directory `map`.
    pub fn tile(&mut self, map: &str, (col, row): TileId, want: Want) -> Result<FarTile> {
        let path = format!("World\\Maps\\{map}\\{map}_{col}_{row}.adt");
        let bytes = self
            .chain
            .read(&path)
            .with_context(|| format!("reading {path}"))?;
        let tile = adt_to_tile_mesh(&bytes).with_context(|| format!("parsing {path}"))?;
        Ok(bake(tile, want, &mut |name| self.palette(name)))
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
