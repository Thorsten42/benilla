//! Overlay metadata from the owner's DBCs and tile geometry from the owner's BLP headers.
//!
//! Follows ClassicAPI's `map/MapExploration.cpp`, `map/Overlays.cpp`.

use crate::creature::{number, rows, string};
use mlua::{Lua, Table, Value};
use std::collections::BTreeMap;

/// `ResolveTiles` reads at most this many tile files per overlay.
const MAX_TILES: usize = 64;

#[derive(Clone, Debug)]
pub struct Tile {
    pub file: String,
    pub width: f64,
    pub height: f64,
    pub uv: [f64; 2],
    pub offset: [f64; 2],
}

#[derive(Clone, Debug, Default)]
pub struct Overlay {
    pub name: String,
    pub path: String,
    pub areas: Vec<u32>,
    pub size: [i32; 2],
    pub offset: [i32; 2],
    pub point: [i32; 2],
    pub hit: [i32; 4],
    /// The resolved grid `[columns, rows]`; `None` for a row with no art.
    pub grid: Option<[usize; 2]>,
    pub upscaled: bool,
    pub tiles: Vec<Tile>,
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    /// Each zone's overlays, keyed by the `AreaTable` id of the first `WorldMapArea` row naming it.
    pub zones: BTreeMap<u32, Vec<Overlay>>,
    /// Each area's `AreaTable.dbc` exploreFlag (its bit in the player's explored zones) and
    /// exploration level (below 0: explored without the bit).
    explore: BTreeMap<u32, (u32, i32)>,
}

/// A BLP2 header's size, as the engine's reader opens it: no other format, no side past 4096.
fn dimensions(bytes: &[u8]) -> Option<[u32; 2]> {
    if bytes.get(..4)? != b"BLP2" {
        return None;
    }
    let w = u32::from_le_bytes(bytes.get(12..16)?.try_into().ok()?);
    let h = u32::from_le_bytes(bytes.get(16..20)?.try_into().ok()?);
    (w > 0 && h > 0 && w <= 4096 && h <= 4096).then_some([w, h])
}

/// The smallest power of two at least `v`, never below 16: the size of the file an edge
/// tile's content was padded to.
fn next_pot(v: i32) -> i32 {
    let mut p = 16;
    while p < v {
        p <<= 1;
    }
    p
}

impl Overlay {
    /// `ResolveTiles` and `TileGeometry`: the grid from the DBC rect, corrected by the art's own
    /// partial edges, and each tile's draw size, texcoords and canvas position.
    fn resolve(&mut self, headers: &[[u32; 2]]) {
        let n = headers.len().min(MAX_TILES);
        let headers = &headers[..n];
        let [w, h] = self.size;
        let db_cols = ((w + 255) / 256).max(1) as usize;
        let db_rows = ((h + 255) / 256).max(1) as usize;
        let cell = headers.iter().flatten().copied().fold(256, u32::max);
        let width_edge = headers.iter().take(db_cols + 1).position(|d| d[0] < cell);
        let mut cols = width_edge.map_or(db_cols, |i| i + 1);
        let height_edge = headers.iter().position(|d| d[1] < cell);
        let mut rows = height_edge.map_or(db_rows, |i| i / cols + 1);
        let mut limit = cols * rows;
        self.upscaled = width_edge.is_none()
            && height_edge.is_none()
            && w % 256 == 0
            && h % 256 == 0
            && n > limit;
        if self.upscaled {
            cols = ((n as f64 * f64::from(w) / f64::from(h)).sqrt() + 0.5).floor() as usize;
            cols = cols.clamp(1, n);
            limit = n;
            rows = n.div_ceil(cols);
        }
        let (cols, rows) = (cols.max(1), rows.max(1));
        self.grid = Some([cols, rows]);
        let scale = f64::from(cell) / 256.0;
        self.tiles = headers
            .iter()
            .take(limit)
            .enumerate()
            .map(|(index, file)| {
                let col = index % cols;
                let row = index / cols;
                let (size, uv, origin) = if self.upscaled {
                    let size = [f64::from(w) / cols as f64, f64::from(h) / rows as f64];
                    (size, [1.0; 2], [col as f64 * size[0], row as f64 * size[1]])
                } else {
                    let mut size = [256.0; 2];
                    let mut uv = [1.0; 2];
                    for (axis, position, last) in [(0, col, cols - 1), (1, row, rows - 1)] {
                        if position != last {
                            continue;
                        }
                        let rem = self.size[axis] - 256 * last as i32;
                        if rem <= 0 {
                            size[axis] = f64::from(file[axis]) / scale;
                        } else {
                            size[axis] = f64::from(rem);
                            uv[axis] = f64::from(rem) / f64::from(next_pot(rem));
                        }
                    }
                    (size, uv, [col as f64 * 256.0, row as f64 * 256.0])
                };
                Tile {
                    file: format!("{}{}", self.path, index + 1),
                    width: size[0],
                    height: size[1],
                    uv,
                    offset: std::array::from_fn(|axis| f64::from(self.offset[axis]) + origin[axis]),
                }
            })
            .collect();
    }

    fn table(&self, lua: &Lua) -> mlua::Result<Table> {
        let table = lua.create_table()?;
        table.set("textureName", self.name.as_str())?;
        table.set("texturePath", self.path.as_str())?;
        for (name, value) in [
            ("textureWidth", self.size[0]),
            ("textureHeight", self.size[1]),
            ("offsetX", self.offset[0]),
            ("offsetY", self.offset[1]),
            ("mapPointX", self.point[0]),
            ("mapPointY", self.point[1]),
            ("hitRectTop", self.hit[0]),
            ("hitRectLeft", self.hit[1]),
            ("hitRectBottom", self.hit[2]),
            ("hitRectRight", self.hit[3]),
        ] {
            table.set(name, value)?;
        }
        table.set(
            "areaIDs",
            lua.create_sequence_from(self.areas.iter().copied())?,
        )?;
        table.set("areaID", self.areas.first().copied().unwrap_or(0))?;
        if let Some([cols, rows]) = self.grid {
            table.set("tileCols", cols)?;
            table.set("tileRows", rows)?;
            table.set("upscaled", self.upscaled)?;
        }
        let tiles = lua.create_table()?;
        let files = lua.create_table()?;
        for (index, tile) in self.tiles.iter().enumerate() {
            let row = lua.create_table()?;
            row.set("file", tile.file.as_str())?;
            for (name, value) in [
                ("width", tile.width),
                ("height", tile.height),
                ("texCoordX", tile.uv[0]),
                ("texCoordY", tile.uv[1]),
                ("offsetX", tile.offset[0]),
                ("offsetY", tile.offset[1]),
            ] {
                row.set(name, value)?;
            }
            tiles.set(index + 1, row)?;
            files.set(index + 1, tile.file.as_str())?;
        }
        table.set("tiles", tiles)?;
        table.set("fileDataIDs", files)?;
        Ok(table)
    }
}

impl Catalog {
    pub fn read(
        read: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let maps = rows(read, "WorldMapArea", 8)?;
        let overlays = rows(read, "WorldMapOverlay", 17)?;
        let areas = rows(read, "AreaTable", 25)?;
        let mut catalog = Self::default();
        for row in areas.records() {
            catalog
                .explore
                .insert(number(row, 0)?, (number(row, 3)?, number(row, 10)? as i32));
        }
        // `RowForAreaID` takes the first row naming an area; a later duplicate is never reached.
        let mut mapping = BTreeMap::new();
        for row in maps.records() {
            let area = number(row, 2)?;
            if catalog.zones.contains_key(&area) {
                continue;
            }
            catalog.zones.insert(area, Vec::new());
            mapping.insert(number(row, 0)?, (area, string(&maps, row, 3)?));
        }
        for row in overlays.records() {
            let Some((area, folder)) = mapping.get(&number(row, 1)?) else {
                continue;
            };
            let signed = |col| number(row, col).map(|n| n as i32);
            let name = string(&overlays, row, 8)?;
            let has_texture = !name.is_empty();
            let folder = if folder.is_empty() { "World" } else { folder };
            let mut overlay = Overlay {
                path: if has_texture {
                    format!("Interface\\WorldMap\\{folder}\\{name}")
                } else {
                    String::new()
                },
                name,
                areas: (2..6)
                    .map(|col| number(row, col))
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .filter(|id| *id != 0)
                    .collect(),
                // A row with no art reports no size.
                size: if has_texture {
                    [signed(9)?, signed(10)?]
                } else {
                    [0, 0]
                },
                offset: [signed(11)?, signed(12)?],
                point: [signed(6)?, signed(7)?],
                hit: [signed(13)?, signed(14)?, signed(15)?, signed(16)?],
                ..Default::default()
            };
            if has_texture {
                let headers: Vec<_> = (1..=MAX_TILES)
                    .map_while(|index| {
                        read(&format!("{}{index}.blp", overlay.path))
                            .and_then(|bytes| dimensions(&bytes))
                    })
                    .collect();
                overlay.resolve(&headers);
            }
            catalog.zones.entry(*area).or_default().push(overlay);
        }
        Ok(catalog)
    }

    /// `IsAreaExplored`: an area below exploration level 0 needs no bit; any other needs its
    /// bit in the player's explored zones. An unknown area is never explored.
    fn area_explored(&self, area: u32, zones: &[u32]) -> bool {
        self.explore.get(&area).is_some_and(|&(bit, level)| {
            level < 0
                || zones
                    .get((bit / 32) as usize)
                    .is_some_and(|w| w & (1 << (bit % 32)) != 0)
        })
    }

    /// The zone's overlays, `which` of them by exploration (`None` is all), as tables: the
    /// argument's area when it is a number, else the zone the world map shows.
    fn overlays(lua: &Lua, area: Value, which: Option<bool>) -> mlua::Result<Table> {
        let area = match area {
            Value::Integer(n) => Some(n as u32),
            Value::Number(n) => Some(n as i64 as u32),
            Value::String(s) => s
                .to_str()
                .ok()
                .and_then(|s| s.trim().parse::<f64>().ok())
                .map(|n| n as i64 as u32),
            _ => None,
        }
        .or_else(|| benilla_ui::script::pfui_host::maps::viewed_area(lua));
        // With no player in the world, no overlay counts as explored.
        let zones = which
            .filter(|_| benilla_ui::script::pfui_host::units::player_guid(lua) != 0)
            .map(|_| benilla_ui::script::pfui_host::maps::explored_zones(lua));
        let catalog = lua.app_data_ref::<Catalog>().expect("map catalog");
        let list = lua.create_table()?;
        for overlay in area
            .and_then(|area| catalog.zones.get(&area))
            .into_iter()
            .flatten()
        {
            let explored = zones.as_deref().is_some_and(|zones| {
                overlay
                    .areas
                    .iter()
                    .any(|&area| catalog.area_explored(area, zones))
            });
            if which.is_none_or(|wanted| explored == wanted) {
                list.raw_set(list.raw_len() + 1, overlay.table(lua)?)?;
            }
        }
        Ok(list)
    }

    pub fn install(&self, lua: &Lua) -> mlua::Result<()> {
        lua.set_app_data(self.clone());
        let api = lua.create_table()?;
        api.set(
            "GetMapOverlays",
            lua.create_function(|lua, area: Value| Self::overlays(lua, area, None))?,
        )?;
        lua.globals().set("C_Map", api)?;
        let exploration = lua.create_table()?;
        exploration.set(
            "GetExploredMapTextures",
            lua.create_function(|lua, area: Value| Self::overlays(lua, area, Some(true)))?,
        )?;
        exploration.set(
            "GetUnexploredMapTextures",
            lua.create_function(|lua, area: Value| Self::overlays(lua, area, Some(false)))?,
        )?;
        lua.globals().set("C_MapExplorationInfo", exploration)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exploration_splits_a_zones_overlays_by_the_explored_bits() {
        let mut script = benilla_ui::script::UiScript::new().unwrap();
        script.keep_calls();
        crate::install(&script).unwrap();
        let mut catalog = Catalog::default();
        let overlay = |name: &str, area: u32| Overlay {
            name: name.into(),
            areas: vec![area],
            ..Default::default()
        };
        catalog
            .zones
            .insert(12, vec![overlay("GOLDSHIRE", 87), overlay("NORTHSHIRE", 9)]);
        catalog.zones.insert(40, vec![overlay("ELWYNNFALLS", 88)]);
        catalog.explore.insert(87, (33, 0));
        catalog.explore.insert(9, (2, 0));
        // Below exploration level 0, an area counts as explored without its bit.
        catalog.explore.insert(88, (5, -1));
        catalog.install(script.lua()).unwrap();
        // Bit 33 is word 1's bit 1: Goldshire explored, Northshire not.
        script.set_world_map_explored(vec![0, 1 << 1]);
        // Before the player is in the world, nothing is explored.
        script
            .run(
                r#"
            assert(table.getn(C_MapExplorationInfo.GetExploredMapTextures(12)) == 0)
            assert(table.getn(C_MapExplorationInfo.GetUnexploredMapTextures(40)) == 1)
        "#,
            )
            .unwrap();
        script.set_unit_guids(&benilla_ui::script::UnitGuids {
            player: 3,
            ..Default::default()
        });
        script
            .run(
                r#"
            assert(table.getn(C_MapExplorationInfo.GetExploredMapTextures(40)) == 1)
            assert(table.getn(C_MapExplorationInfo.GetExploredMapTextures("12")) == 1)
            local explored = C_MapExplorationInfo.GetExploredMapTextures(12)
            local unexplored = C_MapExplorationInfo.GetUnexploredMapTextures(12)
            assert(table.getn(explored) == 1 and explored[1].textureName == "GOLDSHIRE")
            assert(table.getn(unexplored) == 1 and unexplored[1].textureName == "NORTHSHIRE")
            assert(table.getn(C_Map.GetMapOverlays(12)) == 2)
            assert(table.getn(C_MapExplorationInfo.GetUnexploredMapTextures(999)) == 0)
            assert(type(C_Map.GetMapOverlays(999)) == "table")
            assert(C_Map.GetMapOverlays(12)[1].tileCols == nil)
        "#,
            )
            .unwrap();
    }
    #[test]
    fn tile_headers_resolve_padding_slivers_foreign_tails_and_both_hd_layouts() {
        let mut overlay = Overlay {
            path: "Map\\Area".into(),
            size: [500, 300],
            offset: [10, 20],
            ..Default::default()
        };
        overlay.resolve(&[[256, 256], [256, 256], [256, 64], [256, 64], [128, 128]]);
        assert_eq!(overlay.grid, Some([2, 2]));
        assert_eq!(overlay.tiles.len(), 4);
        assert_eq!(overlay.tiles[3].width, 244.0);
        assert_eq!(overlay.tiles[3].height, 44.0);
        assert_eq!(overlay.tiles[3].uv, [244.0 / 256.0, 44.0 / 64.0]);
        assert_eq!(overlay.tiles[3].offset, [266.0, 276.0]);
        overlay.size = [512, 300];
        overlay.resolve(&[
            [256, 256],
            [256, 256],
            [8, 256],
            [256, 64],
            [256, 64],
            [8, 64],
        ]);
        assert_eq!(overlay.grid, Some([3, 2]));
        assert_eq!(overlay.tiles[2].width, 8.0);
        assert_eq!(overlay.tiles[5].uv, [1.0, 44.0 / 64.0]);
        overlay.size = [256, 256];
        overlay.resolve(&[[256, 256]; 4]);
        assert!(overlay.upscaled);
        assert_eq!(overlay.grid, Some([2, 2]));
        assert_eq!(overlay.tiles[3].width, 128.0);
        overlay.size = [500, 300];
        overlay.resolve(&[[512, 512], [512, 512], [512, 128], [512, 128]]);
        assert!(!overlay.upscaled);
        assert_eq!(overlay.tiles[3].uv, [244.0 / 256.0, 44.0 / 64.0]);
        // Only the first columns-plus-one tiles are searched for a narrow column.
        overlay.size = [256, 256];
        overlay.resolve(&[[256, 256], [256, 256], [128, 256], [256, 256]]);
        assert!(overlay.upscaled);
        // At most 64 tiles are read.
        overlay.size = [512, 512];
        overlay.resolve(&[[256, 256]; 70]);
        assert_eq!(overlay.tiles.len(), 64);
    }

    #[test]
    fn only_a_blp2_up_to_4096_is_a_tile() {
        let header = |magic: &[u8; 4], w: u32, h: u32| {
            let mut bytes = magic.to_vec();
            bytes.extend([0; 8]);
            bytes.extend(w.to_le_bytes());
            bytes.extend(h.to_le_bytes());
            bytes
        };
        assert_eq!(dimensions(&header(b"BLP2", 256, 64)), Some([256, 64]));
        assert_eq!(dimensions(&header(b"BLP1", 256, 64)), None);
        assert_eq!(dimensions(&header(b"BLP2", 8192, 64)), None);
        assert_eq!(next_pot(244), 256);
        assert_eq!(next_pot(3), 16);
    }
}
