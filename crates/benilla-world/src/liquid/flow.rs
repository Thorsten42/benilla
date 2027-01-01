//! tortoise: rivers that flow, for `waterDetail`. The reference's water goes nowhere: its sheet
//! plays a ripple texture in place, and the flow its map files have room for (the two records at
//! MCLQ's end) is empty in the 417 river sheets of Elwynn, Redridge and Ashenvale looked at. Here a
//! sheet's corners carry which way and how fast it runs, and the shader moves the waves along with
//! it (`benilla_assets::shaders::water`, "Rivers that flow"). With `waterDetail` off nothing reads
//! them.
//!
//! The way comes from the player's own table, `benilla-config/flow.bin` ([`FlowTable`]). On a tile
//! the table does not have, a river runs where its surface falls ([`downhill`]): the maps' rivers
//! step down in short ramps with level stretches between them, so the ramps run and the stretches
//! lie still.

use std::collections::HashMap;
use std::path::Path;

use bevy::prelude::*;

use benilla_formats::{LiquidKind, LiquidMesh, TILE_SIZE};

/// Corners along a tile's side: 16 chunks of 8 cells, which share those on their edges.
const SIDE: usize = 129;
/// Yards from one corner to the next.
const STEP: f32 = TILE_SIZE / (SIDE - 1) as f32;

/// A table's first bytes.
const MAGIC: &[u8] = b"benilla flow 1\n";
/// The bytes of a map's directory name in a table, filled up with zeros.
const NAME: usize = 32;
/// The bytes of one tile in a table: the map, the tile's column and row, then a signed byte east
/// and one south for every corner, row by row from the north-west.
const RECORD: usize = NAME + 2 + SIDE * SIDE * 2;
/// What one step of such a byte is worth, in yards a second.
const BYTE: f32 = 0.125;

/// Water slower than this, in yards a second, lies still. `liquid.wesl` has the same value.
const STILL: f32 = 0.2;

/// How fast a river runs down a ramp of its own, in yards a second.
const RAMP_SPEED: f32 = 4.0;
/// The fall of a ramp, in yards a yard: none under the first, all of its speed over the second.
const RAMP: (f32, f32) = (0.006, 0.03);
/// How many corners before and behind a ramp the water is drawn along.
const RUN_OUT: usize = 8;

/// A tile by its map's directory in lower case and its column and row.
type TileKey = (String, u8, u8);

/// Which way the rivers run, tile by tile: a player's own table, read once at the start.
#[derive(Resource, Default)]
pub struct FlowTable {
    /// [`SIDE`] rows of corners a tile, each the bytes east and south.
    tiles: HashMap<TileKey, Box<[[i8; 2]]>>,
}

impl FlowTable {
    /// The table in a file. No file is no table; one that does not read is named in the log and
    /// leaves the rivers to their own ramps.
    pub fn read(path: &Path) -> Self {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(e) => {
                warn!("flow table {}: {e}", path.display());
                return Self::default();
            }
        };
        match Self::parse(&bytes) {
            Ok(table) => {
                info!(
                    "flow table: {}, {} tiles",
                    path.display(),
                    table.tiles.len()
                );
                table
            }
            Err(e) => {
                warn!("flow table {}: {e}", path.display());
                Self::default()
            }
        }
    }

    /// The table some bytes hold, or what is wrong with them.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let body = bytes
            .strip_prefix(MAGIC)
            .ok_or_else(|| "not a flow table".to_string())?;
        let (records, rest) = body.as_chunks::<RECORD>();
        if !rest.is_empty() {
            return Err(format!("{} bytes after its last whole tile", rest.len()));
        }
        let tiles = records
            .iter()
            .map(|record| {
                let (name, tile) = record.split_at(NAME);
                let end = name.iter().position(|&b| b == 0).unwrap_or(NAME);
                let map = String::from_utf8_lossy(&name[..end]).to_ascii_lowercase();
                let corners = tile[2..]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|way| way.map(|byte| byte as i8))
                    .collect();
                ((map, tile[0], tile[1]), corners)
            })
            .collect();
        Ok(Self { tiles })
    }
}

/// How one tile's water runs.
pub(super) struct TileFlow {
    /// The tile's north-west corner, WoW's x and y.
    nw: [f32; 2],
    /// East and south in yards a second, [`SIDE`] rows of corners from the north-west.
    ways: Vec<Vec2>,
}

impl TileFlow {
    /// What the table has for the tile `(tx, ty)` of the map in directory `dir`, or else what the
    /// tile's own rivers do; `None` where all of its water lies still.
    pub(super) fn of<'a>(
        table: &FlowTable,
        (dir, tx, ty): (&str, i32, i32),
        sheets: impl Iterator<Item = &'a LiquidMesh>,
    ) -> Option<Self> {
        let nw = [(32 - ty) as f32, (32 - tx) as f32].map(|tiles| tiles * TILE_SIZE);
        let (Ok(column), Ok(row)) = (u8::try_from(tx), u8::try_from(ty)) else {
            return None;
        };
        let ways = match table.tiles.get(&(dir.to_ascii_lowercase(), column, row)) {
            Some(bytes) => bytes
                .iter()
                .map(|&[east, south]| Vec2::new(east.into(), south.into()) * BYTE)
                .collect(),
            None => downhill(nw, sheets)?,
        };
        Some(Self { nw, ways })
    }

    /// The way at one of the tile's corners, by its place in the world.
    fn at(&self, place: [f32; 3]) -> Vec2 {
        self.ways[corner(self.nw, place)]
    }
}

/// Which of a tile's corners lies at a place of it, WoW's x to the north and y to the west.
fn corner(nw: [f32; 2], [north, west, _]: [f32; 3]) -> usize {
    let along = |from: f32, to: f32| ((from - to) / STEP).round().clamp(0.0, 128.0) as usize;
    along(nw[0], north) * SIDE + along(nw[1], west)
}

/// The way of a tile's rivers by their own surface: down every ramp, and some yards on before and
/// behind it, slower and slower. `None` where no river of the tile falls.
fn downhill<'a>(nw: [f32; 2], sheets: impl Iterator<Item = &'a LiquidMesh>) -> Option<Vec<Vec2>> {
    let mut height = vec![f32::NAN; SIDE * SIDE];
    for sheet in sheets.filter(|s| matches!(s.kind, LiquidKind::Still | LiquidKind::Rapids)) {
        // Only wet corners are on a triangle; a dry one has no height.
        for &i in &sheet.indices {
            let place = sheet.positions[i as usize];
            height[corner(nw, place)] = place[2];
        }
    }
    // The wet corners alone are gone through from here on: a river is a strip of its tile, and
    // most tiles have none.
    let river: Vec<usize> = (0..SIDE * SIDE).filter(|&i| !height[i].is_nan()).collect();
    if river.is_empty() {
        return None;
    }
    let wet = |row: usize, col: usize| {
        (row < SIDE && col < SIDE)
            .then(|| height[row * SIDE + col])
            .filter(|h| !h.is_nan())
    };
    // The four corners round one: west, east, north, south.
    let round = |row: usize, col: usize| {
        [
            (row, col.wrapping_sub(1)),
            (row, col + 1),
            (row.wrapping_sub(1), col),
            (row + 1, col),
        ]
    };
    let ramp = |row: usize, col: usize| -> Vec2 {
        let Some(here) = wet(row, col) else {
            return Vec2::ZERO;
        };
        // From one neighbour down to the other, or to the corner itself where one is missing.
        let fall = |from: Option<f32>, to: Option<f32>| {
            let corners = from.is_some() as u8 + to.is_some() as u8;
            (from.unwrap_or(here) - to.unwrap_or(here)) / (STEP * corners.max(1) as f32)
        };
        let [west, east, north, south] = round(row, col).map(|(r, c)| wet(r, c));
        let fall = Vec2::new(fall(west, east), fall(north, south));
        let run = ((fall.length() - RAMP.0) / (RAMP.1 - RAMP.0)).clamp(0.0, 1.0);
        fall.normalize_or_zero() * run * RAMP_SPEED
    };
    let mut ramps = vec![Vec2::ZERO; SIDE * SIDE];
    for &i in &river {
        ramps[i] = ramp(i / SIDE, i % SIDE);
    }
    if river.iter().all(|&i| ramps[i] == Vec2::ZERO) {
        return None;
    }
    // Each round draws the level water along with the mean of what runs beside it; the banks take
    // no part, so the run keeps to the river's bed.
    let level: Vec<usize> = (river.iter().copied())
        .filter(|&i| ramps[i] == Vec2::ZERO)
        .collect();
    let mut ways = ramps;
    let mut before = ways.clone();
    for _ in 0..RUN_OUT {
        before.clone_from(&ways);
        for &i in &level {
            let (sum, count) = round(i / SIDE, i % SIDE)
                .into_iter()
                .filter(|&(r, c)| wet(r, c).is_some())
                .fold((Vec2::ZERO, 0.0), |(sum, n), (r, c)| {
                    (sum + before[r * SIDE + c], n + 1.0)
                });
            ways[i] = sum / f32::max(count, 1.0);
        }
    }
    Some(ways)
}

/// `mesh`, the sheet's own, with the way the water runs at its corners in the vertex colours, red
/// east and green south in yards a second: water on the open map has no other use for them. A sheet
/// that lies still stays as it is, and so does lava, which has its own way of moving.
pub(super) fn carried(mut mesh: Mesh, sheet: &LiquidMesh, flow: Option<&TileFlow>) -> Mesh {
    let Some(flow) = flow.filter(|_| !sheet.kind.is_fullbright()) else {
        return mesh;
    };
    let ways: Vec<Vec2> = sheet.positions.iter().map(|&p| flow.at(p)).collect();
    if ways.iter().any(|way| way.length() > STILL) {
        let colours: Vec<[f32; 4]> = ways.iter().map(|way| [way.x, way.y, 0.0, 1.0]).collect();
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colours);
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;
    use bevy::mesh::{PrimitiveTopology, VertexAttributeValues};

    const TILE: (&str, i32, i32) = ("Azeroth", 32, 32);

    /// A chunk's sheet in the north-west of [`TILE`], whose corner there is the world's middle;
    /// `height` by row and column.
    fn sheet(kind: LiquidKind, height: impl Fn(usize, usize) -> f32) -> LiquidMesh {
        let at = |i: usize| (i / 9, i % 9);
        let positions = (0..81).map(at).map(|(row, col)| {
            let yards = |corners: usize| -(corners as f32 * STEP);
            [yards(row), yards(col), height(row, col)]
        });
        let cells = (0..64).flat_map(|cell| {
            let nw = (cell / 8 * 9 + cell % 8) as u32;
            [nw, nw + 9, nw + 1, nw + 1, nw + 9, nw + 10]
        });
        LiquidMesh {
            grid: [9, 9],
            wet: vec![true; 64],
            drawn: vec![true; 64],
            shared: vec![false; 64],
            positions: positions.collect(),
            uvs: vec![[0.0; 2]; 81],
            depths: vec![1.0; 81],
            indices: cells.collect(),
            sound_nibble: 0,
            material_id: None,
            kind,
        }
    }

    fn of(table: &FlowTable, sheet: &LiquidMesh) -> Option<TileFlow> {
        TileFlow::of(table, TILE, std::iter::once(sheet))
    }

    /// A table of the one tile `(32, 32)` of Azeroth, every corner the same but the second one.
    fn table(all: [i8; 2], second: [i8; 2]) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        let mut name = [0u8; NAME];
        name[..7].copy_from_slice(b"AZEROTH");
        bytes.extend(name);
        bytes.extend([32, 32]);
        for i in 0..SIDE * SIDE {
            let way = if i == 1 { second } else { all };
            bytes.extend(way.map(|byte| byte as u8));
        }
        bytes
    }

    fn colours(mesh: &Mesh) -> Option<Vec<[f32; 4]>> {
        match mesh.attribute(Mesh::ATTRIBUTE_COLOR) {
            Some(VertexAttributeValues::Float32x4(values)) => Some(values.clone()),
            _ => None,
        }
    }

    fn bare() -> Mesh {
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
    }

    /// The table's bytes are an eighth of a yard a second each, by corner from the north-west with
    /// the columns to the east; the heights of a tile it has are not asked.
    #[test]
    fn the_table_says_which_way_a_tiles_water_runs() {
        let table = FlowTable::parse(&table([8, 0], [0, -16])).expect("the table reads");
        let falls_west = sheet(LiquidKind::Still, |_, col| col as f32);
        let flow = of(&table, &falls_west).expect("the tile runs");
        assert_eq!(flow.at([0.0, 0.0, 0.0]), Vec2::new(1.0, 0.0));
        assert_eq!(flow.at([0.0, -STEP, 0.0]), Vec2::new(0.0, -2.0));
        assert_eq!(flow.at([-STEP, 0.0, 0.0]), Vec2::new(1.0, 0.0));
        assert!(
            TileFlow::of(&table, ("Azeroth", 33, 32), std::iter::empty()).is_none(),
            "a tile the table does not have, with no water, lies still"
        );
    }

    #[test]
    fn a_broken_table_is_refused_whole() {
        assert!(FlowTable::parse(b"lamps").is_err());
        let mut short = table([8, 0], [8, 0]);
        short.pop();
        assert!(FlowTable::parse(&short).is_err());
        assert!(FlowTable::parse(MAGIC).is_ok_and(|table| table.tiles.is_empty()));
    }

    /// With no table a river runs down its own surface and some yards on, and level water and the
    /// sea lie still.
    #[test]
    fn a_river_runs_where_its_surface_falls() {
        let none = FlowTable::default();
        // Level for three corners, a fall of a fifth of a yard a corner to the east, level again.
        let step = |_: usize, col: usize| 1.0 - 0.2 * col.clamp(3, 5) as f32;
        let flow = of(&none, &sheet(LiquidKind::Still, step)).expect("the river falls");
        let way = |row: usize, col: usize| flow.ways[row * SIDE + col];
        assert!((way(4, 4) - Vec2::new(RAMP_SPEED, 0.0)).length() < 1e-3);
        assert!(
            way(4, 7).x > 0.0 && way(4, 7).x < way(4, 6).x,
            "slower and slower behind the ramp"
        );
        assert_eq!(way(40, 40), Vec2::ZERO, "no water, no stream");
        assert!(of(&none, &sheet(LiquidKind::Still, |_, _| 3.0)).is_none());
        assert!(of(&none, &sheet(LiquidKind::Ocean, step)).is_none());
    }

    #[test]
    fn only_a_sheet_that_runs_carries_its_way() {
        let runs = FlowTable::parse(&table([8, -8], [8, -8])).expect("the table reads");
        let water = sheet(LiquidKind::Still, |_, _| 0.0);
        let flow = of(&runs, &water);
        let carries = colours(&carried(bare(), &water, flow.as_ref())).expect("it runs");
        assert_eq!(carries, vec![[1.0, -1.0, 0.0, 1.0]; 81]);

        let lava = sheet(LiquidKind::Magma, |_, _| 0.0);
        assert!(colours(&carried(bare(), &lava, flow.as_ref())).is_none());
        let slow = FlowTable::parse(&table([1, 0], [0, 1])).expect("the table reads");
        let flow = of(&slow, &water);
        assert!(colours(&carried(bare(), &water, flow.as_ref())).is_none());
        assert!(colours(&carried(bare(), &water, None)).is_none());
    }
}
