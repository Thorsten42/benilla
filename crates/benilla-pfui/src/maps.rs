//! The world map's data from the owner's DBCs: the `WorldMapArea` rows with their rects and
//! overlays (tile geometry from the owner's BLP headers), `AreaTable`'s exploration fields,
//! `Map.dbc`'s instance types and `AreaTrigger.dbc`'s volumes, and the `uiMapID` every `C_Map`
//! reader keys off: a positive id is an `AreaTable` zone, a negative one `-(WorldMapArea row)` (a
//! continent or an instance map), 947 the whole world. The art itself (whether a background tile
//! ships, an overlay's alpha) is read at the call, once per file. The readers of the map tree
//! and its coordinates are [`crate::map_info`].
//!
//! Follows ClassicAPI's `map/Area.cpp`, `map/MapExploration.cpp`, `map/Overlays.cpp`.

use crate::creature::{localized, number, rows, string};
use mlua::{Lua, Table, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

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

    /// `ArtAlphaAt`: the alpha (0..255) of the overlay's art at a canvas point. Each canvas pixel
    /// takes the texel under its centre, placed as its tile is drawn (`BuildMask`); a later tile
    /// covers an earlier one, a tile that does not decode leaves what lies under it, and a pixel
    /// off the art reads 0.
    // Deviation: until a query lands on one of an overlay's tiles, the DLL tests a point against
    // the tiles' exact edges and answers 0 off them without decoding; once the art is decoded, it
    // reads whole pixels. This reads whole pixels from the first query, so a point within half a
    // pixel outside a tile's edge reads the same whatever was asked before.
    fn alpha_at(&self, files: &Files, [cx, cy]: [f64; 2]) -> u8 {
        let (px, py) = (cx.floor(), cy.floor());
        for tile in self.tiles.iter().rev() {
            let u = (px + 0.5 - tile.offset[0]) / tile.width;
            let v = (py + 0.5 - tile.offset[1]) / tile.height;
            if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                continue;
            }
            let Some(art) = files.alpha(&format!("{}.blp", tile.file)) else {
                continue;
            };
            if art.width == 0 || art.height == 0 {
                continue;
            }
            let fx = ((u * tile.uv[0] * art.width as f64) as usize).min(art.width - 1);
            let fy = ((v * tile.uv[1] * art.height as f64) as usize).min(art.height - 1);
            return art.texels.get(fy * art.width + fx).copied().unwrap_or(0);
        }
        0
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

/// The world map's canvas in pixels and its background tile size, as `WorldMapFrame.xml` authors
/// them (`Map::Area::kMapCanvasWidth`/`Height`, `kMapTileSize`): overlay placements and hit rects
/// are in this space, whatever size the art files have.
pub(crate) const CANVAS: [f64; 2] = [1002.0, 668.0];
pub(crate) const TILE_SIZE: f64 = 256.0;

/// ClassicAPI's whole-world `uiMapID`, retail's own (`Map::Area::kWorldUiMapID`): the world view
/// has no `WorldMapArea` row, and 947 names no zone in the stock or the Turtle `AreaTable`.
pub(crate) const WORLD_UI_MAP_ID: i64 = 947;

/// A `WorldMapArea` row's world rect, read as the DLL reads it (floats widened to double). The
/// map's horizontal runs along world Y (left edge at the larger Y), its vertical along world X
/// (top edge at the larger X).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
}

impl Rect {
    /// A real rect: stray continent rows (Turtle's "World" row) are zero.
    pub fn valid(&self) -> bool {
        self.left - self.right > 0.0 && self.top - self.bottom > 0.0
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.bottom && x <= self.top && y >= self.right && y <= self.left
    }

    /// World Y to 0..1 across the rect, no containment gate.
    pub fn px(&self, y: f64) -> f64 {
        (self.left - y) / (self.left - self.right)
    }

    /// World X to 0..1 down the rect, no containment gate.
    pub fn py(&self, x: f64) -> f64 {
        (self.top - x) / (self.top - self.bottom)
    }
}

/// One `WorldMapArea.dbc` row: its `Map.dbc` map, its `AreaTable` zone (0 for a continent or an
/// instance map), its art folder, its world rect and the `WorldMapOverlay` rows naming it.
#[derive(Clone, Debug, Default)]
pub struct MapArea {
    pub map: u32,
    pub area: u32,
    pub name: String,
    pub rect: Rect,
    pub overlays: Vec<Overlay>,
}

/// What the map readers take of an `AreaTable.dbc` row: its map, its exploreFlag (its bit in the
/// player's explored zones) and its exploration level (below 0: explored without the bit).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Area {
    pub map: u32,
    pub bit: u32,
    pub level: i32,
}

/// One `AreaTrigger.dbc` row: a sphere, or a box where any box size is not 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Trigger {
    pub map: u32,
    pub position: [f32; 3],
    pub radius: f32,
    /// Length, width and height.
    pub size: [f32; 3],
    pub yaw: f32,
}

type Reader = dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync;

/// An art file's alpha plane, the level-0 texels' alpha bytes, row by row.
struct Alpha {
    width: usize,
    height: usize,
    texels: Vec<u8>,
}

#[derive(Default)]
struct FileCache {
    exists: HashMap<String, bool>,
    alpha: HashMap<String, Option<Arc<Alpha>>>,
}

/// The install's files as the map readers ask for them at the call: whether a background tile
/// ships, and an overlay tile's alpha, each read once per process (the DLL decodes an overlay's
/// art on the first query that lands on it and keeps it for the session).
#[derive(Clone)]
pub struct Files {
    read: Arc<Reader>,
    cache: Arc<Mutex<FileCache>>,
}

impl std::fmt::Debug for Files {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Files")
    }
}

impl Files {
    pub fn new(read: impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static) -> Self {
        Self {
            read: Arc::new(read),
            cache: Arc::default(),
        }
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, FileCache> {
        self.cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// `Storm::File::Exists`: whether the install has `path`.
    pub(crate) fn exists(&self, path: &str) -> bool {
        if let Some(&known) = self.cache().exists.get(path) {
            return known;
        }
        let found = (self.read)(path).is_some();
        self.cache().exists.insert(path.to_owned(), found);
        found
    }

    /// The BLP at `path` decoded (`BlpReader::DecodeBgra`), as its alpha plane; `None` for a file
    /// that is missing or does not decode.
    fn alpha(&self, path: &str) -> Option<Arc<Alpha>> {
        if let Some(known) = self.cache().alpha.get(path) {
            return known.clone();
        }
        let decoded = (self.read)(path)
            .and_then(|bytes| benilla_blp::decode(&bytes).ok())
            .and_then(|blp| blp.mips.into_iter().next())
            .map(|level| {
                Arc::new(Alpha {
                    width: level.width as usize,
                    height: level.height as usize,
                    texels: level
                        .rgba
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|px| px[3])
                        .collect(),
                })
            });
        self.cache().alpha.insert(path.to_owned(), decoded.clone());
        decoded
    }
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    /// `WorldMapArea.dbc` by row id, in id order as the DLL walks it.
    pub rows: BTreeMap<u32, MapArea>,
    /// `AreaTable.dbc` by area id.
    pub areas: BTreeMap<u32, Area>,
    /// `Map.dbc`'s `InstanceType` by map id: 0 open world, 1 dungeon, 2 raid, 3 battleground.
    pub map_types: BTreeMap<u32, i32>,
    /// `AreaTrigger.dbc` by trigger id.
    pub triggers: BTreeMap<u32, Trigger>,
    /// The art the readers decide by at the call; `None` answers as an install without it.
    pub files: Option<Files>,
}

/// The localized names the map readers return, in the client's locale slot (an empty string is
/// none, as `DBC::LocalizedString` reads it).
#[derive(Clone, Debug, Default)]
pub struct Names {
    /// `AreaTable.dbc`'s `AreaName` by area id.
    pub areas: BTreeMap<u32, String>,
    /// `Map.dbc`'s `MapName` by map id.
    pub maps: BTreeMap<u32, String>,
}

impl Names {
    pub fn read(
        read: &dyn Fn(&str) -> Option<Vec<u8>>,
        locale: &str,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let slot = crate::creature::locale_slot(locale);
        let mut names = Self::default();
        for (table, fields, column, into) in [
            ("AreaTable", 25, 11, &mut names.areas),
            ("Map", 42, 4, &mut names.maps),
        ] {
            let set = rows(read, table, fields)?;
            for row in set.records() {
                let name = localized(&set, row, column, slot)?;
                if !name.is_empty() {
                    into.insert(number(row, 0)?, name);
                }
            }
        }
        Ok(names)
    }

    pub fn install(&self, lua: &Lua) -> mlua::Result<()> {
        lua.set_app_data(self.clone());
        Ok(())
    }

    pub(crate) fn area(&self, area: u32) -> Option<&str> {
        self.areas.get(&area).map(String::as_str)
    }

    pub(crate) fn map(&self, map: u32) -> Option<&str> {
        self.maps.get(&map).map(String::as_str)
    }
}

impl Catalog {
    pub fn read(
        read: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let maps = rows(read, "WorldMapArea", 8)?;
        let overlays = rows(read, "WorldMapOverlay", 17)?;
        let areas = rows(read, "AreaTable", 25)?;
        let map_rows = rows(read, "Map", 42)?;
        let triggers = rows(read, "AreaTrigger", 10)?;
        let float = |row, col| number(row, col).map(f32::from_bits);
        let mut catalog = Self::default();
        for row in areas.records() {
            catalog.areas.insert(
                number(row, 0)?,
                Area {
                    map: number(row, 1)?,
                    bit: number(row, 3)?,
                    level: number(row, 10)? as i32,
                },
            );
        }
        for row in map_rows.records() {
            catalog
                .map_types
                .insert(number(row, 0)?, number(row, 2)? as i32);
        }
        for row in triggers.records() {
            catalog.triggers.insert(
                number(row, 0)?,
                Trigger {
                    map: number(row, 1)?,
                    position: [float(row, 2)?, float(row, 3)?, float(row, 4)?],
                    radius: float(row, 5)?,
                    size: [float(row, 6)?, float(row, 7)?, float(row, 8)?],
                    yaw: float(row, 9)?,
                },
            );
        }
        for row in maps.records() {
            catalog.rows.insert(
                number(row, 0)?,
                MapArea {
                    map: number(row, 1)?,
                    area: number(row, 2)?,
                    name: string(&maps, row, 3)?,
                    rect: Rect {
                        left: f64::from(float(row, 4)?),
                        right: f64::from(float(row, 5)?),
                        top: f64::from(float(row, 6)?),
                        bottom: f64::from(float(row, 7)?),
                    },
                    overlays: Vec::new(),
                },
            );
        }
        for row in overlays.records() {
            let Some(area) = catalog.rows.get_mut(&number(row, 1)?) else {
                continue;
            };
            let signed = |col| number(row, col).map(|n| n as i32);
            let name = string(&overlays, row, 8)?;
            let has_texture = !name.is_empty();
            let folder = if area.name.is_empty() {
                "World"
            } else {
                &area.name
            };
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
            area.overlays.push(overlay);
        }
        Ok(catalog)
    }

    /// The catalog reading its art through `files` at the call.
    pub fn with_files(mut self, files: Files) -> Self {
        self.files = Some(files);
        self
    }

    /// `RowForAreaID`: the first row naming `area`; a later duplicate is never reached.
    pub(crate) fn row_for_area(&self, area: u32) -> Option<u32> {
        self.rows
            .iter()
            .find(|(_, row)| row.area == area)
            .map(|(&id, _)| id)
    }

    /// `RowForUiMapID`: a positive id is a zone's first row, a negative one the row it negates;
    /// the world map and 0 have none.
    pub(crate) fn row_for_ui_map(&self, id: i64) -> Option<u32> {
        if id > 0 {
            return u32::try_from(id).ok().and_then(|a| self.row_for_area(a));
        }
        u32::try_from(-id)
            .ok()
            .filter(|row| *row != 0 && self.rows.contains_key(row))
    }

    pub(crate) fn row(&self, row: u32) -> Option<&MapArea> {
        self.rows.get(&row)
    }

    /// `ContinentRowForMapID`: the map's `areaID == 0` row with a real rect, so a stray
    /// zero-rect row (Turtle's "World" row) never wins.
    pub(crate) fn continent_row(&self, map: u32) -> Option<u32> {
        self.rows
            .iter()
            .find(|(_, row)| row.map == map && row.area == 0 && row.rect.valid())
            .map(|(&id, _)| id)
    }

    /// `Map::Instance::Type`: the map's `InstanceType`, -1 for a map with no row.
    pub(crate) fn map_type(&self, map: u32) -> i32 {
        self.map_types.get(&map).copied().unwrap_or(-1)
    }

    /// `IsStrayRow`: an `areaID == 0` row of a world map that is not that map's continent row
    /// names no map.
    pub(crate) fn is_stray(&self, row: u32, map: u32) -> bool {
        self.map_type(map) == 0 && self.continent_row(map) != Some(row)
    }

    /// `PercentInRow`: world (x, y) as 0..1 on the row's rect, with no containment gate; `None`
    /// for a missing row or a degenerate rect.
    pub(crate) fn percent_in_row(&self, row: u32, x: f32, y: f32) -> Option<(f64, f64)> {
        let rect = self.row(row)?.rect;
        rect.valid()
            .then(|| (rect.px(f64::from(y)), rect.py(f64::from(x))))
    }

    /// `WorldFromRow`: a 0..1 point on the row back to world `(x, y)`.
    pub(crate) fn world_from_row(&self, row: u32, px: f64, py: f64) -> Option<(f64, f64)> {
        let r = self.row(row)?.rect;
        r.valid().then_some((
            r.top - py * (r.top - r.bottom),
            r.left - px * (r.left - r.right),
        ))
    }

    /// `OverlayMargin`: how deep inside the row's overlay hit rects a 0..100 map point lies, the
    /// best of the normalized margins to the nearest edge (0 at an edge, 0.5 at the centre); -1
    /// on none of them.
    fn overlay_margin(&self, row: &MapArea, map_x: f64, map_y: f64) -> f64 {
        let cx = map_x / 100.0 * CANVAS[0];
        let cy = map_y / 100.0 * CANVAS[1];
        let mut best = -1.0;
        for overlay in &row.overlays {
            let [top, left, bottom, right] = overlay.hit.map(f64::from);
            let (width, height) = (right - left, bottom - top);
            if width <= 0.0 || height <= 0.0 {
                continue;
            }
            if cx < left || cx > right || cy < top || cy > bottom {
                continue;
            }
            let margin =
                ((cx - left).min(right - cx) / width).min((cy - top).min(bottom - cy) / height);
            if margin > best {
                best = margin;
            }
        }
        best
    }

    /// `ZonePercent`: the zone a world point on `map` lies in and its 0..100 position there. Of
    /// the zone rows whose rect holds it, the one whose overlay it lies deepest in wins, else the
    /// one it lies deepest in by rect; `None` when no zone rect holds it.
    pub(crate) fn zone_percent(&self, map: i64, x: f32, y: f32) -> Option<(u32, f64, f64)> {
        let (x, y) = (f64::from(x), f64::from(y));
        let mut land: Option<(f64, u32, f64, f64)> = None;
        let mut by_rect: Option<(f64, u32, f64, f64)> = None;
        for row in self.rows.values() {
            let r = row.rect;
            if i64::from(row.map) != map || row.area == 0 || !r.valid() || !r.contains(x, y) {
                continue;
            }
            let map_x = r.px(y) * 100.0;
            let map_y = r.py(x) * 100.0;
            let margin_x = (x - r.bottom).min(r.top - x) / (r.top - r.bottom);
            let margin_y = (y - r.right).min(r.left - y) / (r.left - r.right);
            let margin = margin_x.min(margin_y);
            if by_rect.is_none_or(|best| margin > best.0) {
                by_rect = Some((margin, row.area, map_x, map_y));
            }
            let depth = self.overlay_margin(row, map_x, map_y);
            if depth >= 0.0 && land.is_none_or(|best| depth > best.0) {
                land = Some((depth, row.area, map_x, map_y));
            }
        }
        land.or(by_rect).map(|(_, area, x, y)| (area, x, y))
    }

    /// `CurrentViewRow`: the row the world map shows. A continent is its `areaID == 0` row by
    /// position in file order (`0x4a5d00`'s list), a zone its row on that continent's map.
    pub(crate) fn viewed_row(&self, lua: &Lua) -> Option<u32> {
        use benilla_ui::script::pfui_host::maps::{viewed_map, ViewedMap};
        let continent = |index| {
            self.rows
                .iter()
                .filter(|(_, row)| row.area == 0)
                .nth(index)
                .map(|(&id, row)| (id, row.map))
        };
        match viewed_map(lua) {
            ViewedMap::World => None,
            ViewedMap::Direct(row) => Some(row),
            ViewedMap::Continent(index) => continent(index).map(|(id, _)| id),
            ViewedMap::Zone { continent: c, area } => {
                let map = continent(c).map(|(_, map)| map);
                self.rows
                    .iter()
                    .find(|(_, row)| row.area == area && Some(row.map) == map)
                    .map(|(&id, _)| id)
                    .or_else(|| self.row_for_area(area))
            }
        }
    }

    /// `IsAreaExplored`: an id with no row never is; an area below exploration level 0 needs no
    /// bit; any other needs its bit in the player's explored zones.
    fn area_explored(&self, area: u32, zones: &[u32]) -> bool {
        self.areas.get(&area).is_some_and(|row| {
            row.level < 0
                || zones
                    .get((row.bit / 32) as usize)
                    .is_some_and(|w| w & (1 << (row.bit % 32)) != 0)
        })
    }

    /// The zone's overlays, `which` of them by exploration (`None` is all), as tables: the
    /// argument's area when it is a number, else the row the world map shows.
    fn overlays(lua: &Lua, area: Value, which: Option<bool>) -> mlua::Result<Table> {
        let area = number_arg(lua, &area);
        // With no player in the world, no overlay counts as explored.
        let zones = which
            .filter(|_| benilla_ui::script::pfui_host::units::player_guid(lua) != 0)
            .map(|_| benilla_ui::script::pfui_host::maps::explored_zones(lua));
        let catalog = lua.app_data_ref::<Catalog>().expect("map catalog");
        let row = match area {
            Some(area) => catalog.row_for_area(area as i64 as u32),
            None => catalog.viewed_row(lua),
        };
        let list = lua.create_table()?;
        for overlay in row
            .and_then(|row| catalog.row(row))
            .into_iter()
            .flat_map(|row| &row.overlays)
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

    /// `C_MapExplorationInfo.GetExploredAreaIDsAtPosition(uiMapID, pos)`: the explored areas
    /// whose revealed art covers at least half the pixel under a 0..1 map point, the most opaque
    /// first (equal alpha in DBC order), an overlay's own areas in its order, each once; nil with
    /// none, no map, no position or no player.
    fn explored_areas_at(lua: &Lua, (map, pos): (Value, Value)) -> mlua::Result<Value> {
        let map = number_arg(lua, &map);
        let pos = read_vector(lua, &pos)?;
        if benilla_ui::script::pfui_host::units::player_guid(lua) == 0 {
            return Ok(Value::Nil);
        }
        let zones = benilla_ui::script::pfui_host::maps::explored_zones(lua);
        let catalog = lua.app_data_ref::<Catalog>().expect("map catalog");
        let row = map.and_then(|id| catalog.row_for_ui_map(id as i64));
        let (Some(row), Some((nx, ny))) = (row.and_then(|row| catalog.row(row)), pos) else {
            return Ok(Value::Nil);
        };
        let at = [nx * CANVAS[0], ny * CANVAS[1]];
        let mut hits: Vec<(u8, &Overlay)> = row
            .overlays
            .iter()
            .filter(|o| o.areas.iter().any(|&a| catalog.area_explored(a, &zones)))
            .filter_map(|o| {
                let alpha = catalog.files.as_ref().map_or(0, |f| o.alpha_at(f, at));
                (alpha >= ART_COVERAGE).then_some((alpha, o))
            })
            .collect();
        hits.sort_by_key(|hit| std::cmp::Reverse(hit.0));
        let mut seen = Vec::new();
        for (_, overlay) in hits {
            for &area in &overlay.areas {
                if catalog.area_explored(area, &zones) && !seen.contains(&area) {
                    seen.push(area);
                }
            }
        }
        if seen.is_empty() {
            return Ok(Value::Nil);
        }
        Ok(Value::Table(lua.create_sequence_from(seen)?))
    }

    /// Hold this catalog in the VM: the map readers take it at the call.
    pub fn install(&self, lua: &Lua) -> mlua::Result<()> {
        lua.set_app_data(self.clone());
        Ok(())
    }
}

/// An overlay counts at a point when its art covers at least half the pixel.
const ART_COVERAGE: u8 = 128;

/// A number argument as `lua_isnumber` takes one (a numeric string too).
pub(crate) fn number_arg(lua: &Lua, value: &Value) -> Option<f64> {
    lua.coerce_number(value.clone()).ok().flatten()
}

/// `Map::ReadVector2D`: a table's `x` and `y` as numbers (0 for anything else), `None` for
/// anything but a table.
pub(crate) fn read_vector(lua: &Lua, value: &Value) -> mlua::Result<Option<(f64, f64)>> {
    let Value::Table(t) = value else {
        return Ok(None);
    };
    let field =
        |key| -> mlua::Result<f64> { Ok(number_arg(lua, &t.get::<Value>(key)?).unwrap_or(0.0)) };
    Ok(Some((field("x")?, field("y")?)))
}

/// The environment of the innermost Lua function on the stack, the global table when there is
/// none (`MixinTable::PushCallerEnvironment`). The layer's own Lua functions are C ones in the
/// DLL, so they are passed over.
fn caller_env(lua: &Lua) -> Table {
    let own = benilla_ui::script::pfui_host::own_globals::table(lua).ok();
    let mut level = 0;
    while let Some(found) = lua.inspect_stack(level, |frame| {
        let what = frame.source().what;
        (what != "C" && what != "tail")
            .then(|| frame.function().environment())
            .flatten()
    }) {
        if let Some(env) = found.filter(|env| Some(env) != own.as_ref()) {
            return env;
        }
        level += 1;
    }
    lua.globals()
}

/// `Map::PushVector2D`: a copy of the caller's `Vector2DMixin` with `x` and `y`
/// (`MixinTable::Push`); an error, with no position, when the mixin is missing.
pub(crate) fn vector(lua: &Lua, x: f64, y: f64) -> mlua::Result<Table> {
    let Value::Table(mixin) = caller_env(lua).raw_get::<Value>("Vector2DMixin")? else {
        return Err(mlua::Error::runtime(
            "unable to find mixin or metatable (Vector2DMixin)",
        ));
    };
    let out = lua.create_table()?;
    for pair in mixin.pairs::<Value, Value>() {
        let (key, value) = pair?;
        out.raw_set(key, value)?;
    }
    out.raw_set("x", x)?;
    out.raw_set("y", y)?;
    Ok(out)
}

/// The named table of the global environment, made when absent.
pub(crate) fn namespace(lua: &Lua, name: &str) -> mlua::Result<Table> {
    match lua.globals().get::<Value>(name)? {
        Value::Table(t) => Ok(t),
        _ => {
            let t = lua.create_table()?;
            lua.globals().set(name, t.clone())?;
            Ok(t)
        }
    }
}

/// Install the map readers, with empty catalogs until the host's are installed.
pub fn install(lua: &Lua) -> mlua::Result<()> {
    Catalog::default().install(lua)?;
    Names::default().install(lua)?;
    let api = namespace(lua, "C_Map")?;
    api.set(
        "GetMapOverlays",
        lua.create_function(|lua, area: Value| Catalog::overlays(lua, area, None))?,
    )?;
    crate::map_info::install(lua, &api)?;
    crate::waypoint::install(lua, &api)?;
    let exploration = namespace(lua, "C_MapExplorationInfo")?;
    exploration.set(
        "GetExploredMapTextures",
        lua.create_function(|lua, area: Value| Catalog::overlays(lua, area, Some(true)))?,
    )?;
    exploration.set(
        "GetUnexploredMapTextures",
        lua.create_function(|lua, area: Value| Catalog::overlays(lua, area, Some(false)))?,
    )?;
    exploration.set(
        "GetExploredAreaIDsAtPosition",
        lua.create_function(Catalog::explored_areas_at)?,
    )?;
    let gossip = namespace(lua, "C_GossipInfo")?;
    gossip.set(
        "GetPoiForUiMapID",
        lua.create_function(|lua, id: Value| {
            let Some(id) = number_arg(lua, &id) else {
                return Err(mlua::Error::runtime(
                    "Usage: local gossipPoiID = C_GossipInfo.GetPoiForUiMapID(uiMapID)",
                ));
            };
            let catalog = lua.app_data_ref::<Catalog>().expect("map catalog");
            Ok(marker_row(lua, &catalog, id as i32).map(|_| GOSSIP_POI_ID))
        })?,
    )?;
    gossip.set(
        "GetPoiInfo",
        lua.create_function(|lua, (id, poi): (Value, Value)| {
            let (Some(id), Some(poi)) = (number_arg(lua, &id), number_arg(lua, &poi)) else {
                return Err(mlua::Error::runtime(
                    "Usage: local gossipPoiInfo = C_GossipInfo.GetPoiInfo(uiMapID, gossipPoiID)",
                ));
            };
            if poi as i32 != GOSSIP_POI_ID as i32 {
                return Ok(None);
            }
            let placed = {
                let catalog = lua.app_data_ref::<Catalog>().expect("map catalog");
                marker_row(lua, &catalog, id as i32).and_then(|(row, marker)| {
                    let (px, py) = catalog.percent_in_row(row, marker.x, marker.y)?;
                    ((0.0..=1.0).contains(&px) && (0.0..=1.0).contains(&py))
                        .then_some((px, py, marker))
                })
            };
            let Some((px, py, marker)) = placed else {
                return Ok(None);
            };
            let info = lua.create_table()?;
            info.set("name", marker.name)?;
            info.set("textureIndex", marker.icon)?;
            info.set("position", vector(lua, px, py)?)?;
            info.set("inBattleMap", (marker.flags >> 9) & 1 != 0)?;
            Ok(Some(info))
        })?,
    )?;
    Ok(())
}

/// `Poi.cpp`'s `kGossipPoiID`: the engine's one marker slot.
const GOSSIP_POI_ID: f64 = 1.0;

/// `Poi.cpp`'s `MarkerRow`: the `WorldMapArea` row of `ui_map` and the live marker when the row
/// has a rect (`RowRect`) and the marker is on its map, else `None`.
fn marker_row(
    lua: &Lua,
    catalog: &Catalog,
    ui_map: i32,
) -> Option<(u32, benilla_ui::script::pfui_host::gossip_info::GossipPoi)> {
    let marker = benilla_ui::script::pfui_host::gossip_info::gossip_poi(lua)
        .filter(|m| m.x != 0.0 || m.y != 0.0)?;
    let row = catalog.row_for_ui_map(i64::from(ui_map))?;
    let area = catalog.row(row)?;
    (area.rect.valid() && area.map == marker.map).then_some((row, marker))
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
        let zone = |area, overlays| MapArea {
            area,
            overlays,
            ..Default::default()
        };
        catalog.rows.insert(
            3,
            zone(12, vec![overlay("GOLDSHIRE", 87), overlay("NORTHSHIRE", 9)]),
        );
        catalog
            .rows
            .insert(5, zone(40, vec![overlay("ELWYNNFALLS", 88)]));
        let area = |bit, level| Area {
            bit,
            level,
            ..Default::default()
        };
        catalog.areas.insert(87, area(33, 0));
        catalog.areas.insert(9, area(2, 0));
        // Below exploration level 0, an area counts as explored without its bit.
        catalog.areas.insert(88, area(5, -1));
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
    /// A raw BGRA BLP2 of `w` by `h` texels, all of alpha `alpha`.
    fn raw_blp(w: u32, h: u32, alpha: u8) -> Vec<u8> {
        let mut bytes = b"BLP2".to_vec();
        bytes.extend(1u32.to_le_bytes());
        bytes.extend([3, 8, 0, 0]);
        bytes.extend(w.to_le_bytes());
        bytes.extend(h.to_le_bytes());
        let mut offsets = [0u32; 16];
        let mut sizes = [0u32; 16];
        offsets[0] = 148;
        sizes[0] = w * h * 4;
        for word in offsets.into_iter().chain(sizes) {
            bytes.extend(word.to_le_bytes());
        }
        for _ in 0..w * h {
            bytes.extend([0, 0, 0, alpha]);
        }
        bytes
    }

    #[test]
    fn explored_areas_at_a_point_follow_the_revealed_arts_alpha() {
        let mut script = benilla_ui::script::UiScript::new().unwrap();
        script.keep_calls();
        crate::install(&script).unwrap();
        let tile = |file: &str, side: f64| Tile {
            file: file.into(),
            width: side,
            height: side,
            uv: [1.0; 2],
            offset: [0.0; 2],
        };
        let overlay = |areas: Vec<u32>, file: &str, side| Overlay {
            areas,
            tiles: vec![tile(file, side)],
            ..Default::default()
        };
        let mut catalog = Catalog::default();
        catalog.rows.insert(
            2,
            MapArea {
                area: 12,
                overlays: vec![
                    overlay(vec![87], "Art\\A", 256.0),
                    overlay(vec![88, 87], "Art\\B", 128.0),
                    overlay(vec![9], "Art\\C", 256.0),
                    overlay(vec![88], "Art\\Faint", 256.0),
                ],
                ..Default::default()
            },
        );
        for (area, bit) in [(87, 1), (88, 2), (9, 3)] {
            catalog.areas.insert(
                area,
                Area {
                    bit,
                    ..Default::default()
                },
            );
        }
        let files: HashMap<String, Vec<u8>> = HashMap::from([
            ("Art\\A.blp".to_owned(), raw_blp(2, 2, 200)),
            ("Art\\B.blp".to_owned(), raw_blp(1, 1, 255)),
            ("Art\\C.blp".to_owned(), raw_blp(1, 1, 255)),
            ("Art\\Faint.blp".to_owned(), raw_blp(1, 1, 127)),
        ]);
        catalog = catalog.with_files(Files::new(move |path| files.get(path).cloned()));
        catalog.install(script.lua()).unwrap();
        script.set_world_map_explored(vec![(1 << 1) | (1 << 2)]);
        let probe = r#"
            local function at(map, x, y)
              return C_MapExplorationInfo.GetExploredAreaIDsAtPosition(map, { x = x / 1002, y = y / 668 })
            end
        "#;
        script
            .run(&format!(
                "{probe} assert(at(12, 10, 10) == nil, 'no player')"
            ))
            .unwrap();
        script.set_unit_guids(&benilla_ui::script::UnitGuids {
            player: 3,
            ..Default::default()
        });
        script
            .run(&format!(
                r#"{probe}
            -- The opaque B over A first, each area once; C is unexplored, Faint below half.
            local ids = at(12, 10, 10)
            assert(table.getn(ids) == 2 and ids[1] == 88 and ids[2] == 87)
            ids = at(-2, 200, 200)
            assert(table.getn(ids) == 1 and ids[1] == 87)
            assert(at(12, 500, 500) == nil and at(13, 10, 10) == nil)
            assert(C_MapExplorationInfo.GetExploredAreaIDsAtPosition(12) == nil)
        "#
            ))
            .unwrap();
    }

    #[test]
    fn the_viewed_row_follows_the_world_maps_selection() {
        use benilla_ui::script::{WorldMapContinentView, WorldMapZoneView};
        let mut script = benilla_ui::script::UiScript::new().unwrap();
        script.keep_calls();
        crate::install(&script).unwrap();
        let mut catalog = Catalog::default();
        let row = |map, area, size: f64| MapArea {
            map,
            area,
            rect: Rect {
                left: size,
                top: 2.0 * size,
                ..Default::default()
            },
            ..Default::default()
        };
        // A zone row of another map naming the same area comes first by id.
        catalog.rows.extend([
            (1, row(1, 12, 1.0)),
            (2, row(0, 0, 10.0)),
            (3, row(0, 12, 100.0)),
        ]);
        catalog.install(script.lua()).unwrap();
        script.set_world_map_catalog(vec![WorldMapContinentView {
            zones: vec![WorldMapZoneView {
                area_id: 12,
                ..Default::default()
            }],
            ..Default::default()
        }]);
        script
            .run(
                r#"
            assert(C_Map.GetMapWorldSize() == nil)
            SetMapZoom(1)
            local w, h = C_Map.GetMapWorldSize()
            assert(w == 10 and h == 20)
            SetMapZoom(1, 1)
            assert(C_Map.GetMapWorldSize() == 100)
            assert(C_Map.GetMapWorldSize(12) == 1)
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
