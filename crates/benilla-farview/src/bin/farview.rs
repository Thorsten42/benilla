//! Looks at the far view's data without the game: one tile's pictures and mesh sizes, a view
//! drawn from far tiles alone, or the landmarks around a point. It reads the install and writes
//! PNGs where it is told to.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result};
use benilla_farview::draw::{sample, Camera, Canvas, Fragment, Vertex};
use benilla_farview::landmark::{FarCopy, Key, Kind};
use benilla_farview::{lattice, ring, Baker, FarTile, Landmark, Picture, Want, LEVEL_ERRORS};
use benilla_formats::{Chain, LiquidKind, MAP_CENTER, TILE_SIZE};
use clap::{Args, Parser, Subcommand};

#[derive(Parser)]
#[command(about = "Bakes and draws the far view's terrain data")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// One tile: its colour picture, shading map and mesh sizes.
    Tile {
        #[arg(long)]
        map: String,
        /// Column and row, as in `Map_<column>_<row>.adt`.
        #[arg(long, value_parser = pair::<u32>)]
        tile: (u32, u32),
        /// The folder the pictures go to.
        #[arg(long)]
        out: PathBuf,
    },
    /// A view from a point, drawn from far tiles alone.
    View(View),
    /// The landmarks around a point: each file's placements and what its far copy is made of.
    Landmarks {
        #[arg(long)]
        map: String,
        /// World x,y as `.gps` prints them.
        #[arg(long, value_parser = pair::<f32>, allow_hyphen_values = true)]
        at: (f32, f32),
        /// How far tiles are read, yards.
        #[arg(long, default_value_t = 6500.0)]
        reach: f32,
        /// Lists each far copy's draws under its file.
        #[arg(long)]
        parts: bool,
        /// A folder each tree's card is written to as a picture.
        #[arg(long)]
        cards: Option<PathBuf>,
    },
}

#[derive(Args)]
struct View {
    #[arg(long)]
    map: String,
    /// World x,y as `.gps` prints them.
    #[arg(long, value_parser = pair::<f32>, allow_hyphen_values = true)]
    at: (f32, f32),
    /// The client's far-clip wall, yards: a tile is reduced for no nearer view than from there.
    #[arg(long, default_value_t = 1277.0)]
    farclip: f32,
    /// Degrees clockwise from north.
    #[arg(long, default_value_t = 0.0)]
    bearing: f32,
    #[arg(long, default_value_t = 3.0, allow_negative_numbers = true)]
    pitch: f32,
    /// Horizontal field of view in degrees.
    #[arg(long, default_value_t = 80.0)]
    fov: f32,
    #[arg(long, default_value_t = 6000.0)]
    horizon: f32,
    /// The zone's authored fog distance in yards; 0 draws no fog.
    #[arg(long, default_value_t = 0.0)]
    zone_fog: f32,
    /// The zone's fog start as a fraction of its end.
    #[arg(long, default_value_t = 0.1, allow_negative_numbers = true)]
    fog_start: f32,
    /// Yards above the ground or the sea.
    #[arg(long, default_value_t = 8.0)]
    eye_up: f32,
    #[arg(long)]
    out: PathBuf,
}

/// `a,b` as two numbers.
fn pair<T: std::str::FromStr>(text: &str) -> Result<(T, T), String> {
    let numbers = text
        .split_once(',')
        .and_then(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?)));
    numbers.ok_or_else(|| format!("'{text}' is not two numbers with a comma between"))
}

/// The sky and fog colour of a drawn view.
const SKY: [f32; 3] = [0.67, 0.73, 0.82];

/// A clear morning's light, near Elwynn's.
const AMBIENT: [f32; 3] = [0.42, 0.46, 0.52];
const DIFFUSE: [f32; 3] = [0.85, 0.75, 0.58];
/// Towards the sun, in the shading map's axes: east, up, south.
const SUN: [f32; 3] = [0.35, 0.82, 0.45];

/// The install's archives, open once for every thread.
fn archives() -> Result<Arc<Chain>> {
    let data = benilla_formats::wow_data().context("no WoW install found")?;
    Ok(Arc::new(Chain::open(&data)?))
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Tile { map, tile, out } => one_tile(&map, tile, &out),
        Command::View(view) => draw_view(&view),
        Command::Landmarks {
            map,
            at,
            reach,
            parts,
            cards,
        } => list_landmarks(&map, at, reach, parts, cards.as_deref()),
    }
}

/// Prints the landmarks of the tiles within `reach` of `at`, by file, largest draw first.
fn list_landmarks(
    map: &str,
    at: (f32, f32),
    reach: f32,
    detail: bool,
    cards: Option<&Path>,
) -> Result<()> {
    let start = Instant::now();
    let mut baker = Baker::new(archives()?);
    let want = Want {
        landmarks: true,
        ..Want::default()
    };
    let mut placed: HashMap<Key, Landmark> = HashMap::new();
    let mut tiles = 0;
    for (_, id) in ring::tiles_within([at.0, at.1], reach) {
        // A position without a tile is the sea.
        let Ok(tile) = baker.tile(map, id, want) else {
            continue;
        };
        tiles += 1;
        for landmark in tile.landmarks.unwrap_or_default() {
            placed.entry(landmark.key()).or_insert(landmark);
        }
    }
    let read = start.elapsed().as_secs_f32();
    let mut files: HashMap<(Kind, &str), (usize, usize)> = HashMap::new();
    let mut largest: HashMap<&str, f32> = HashMap::new();
    for landmark in placed.values() {
        let scale = largest.entry(&landmark.file).or_default();
        *scale = scale.max(landmark.scale);
        let entry = files.entry((landmark.kind, &landmark.file)).or_default();
        entry.0 += 1;
        entry.1 += usize::from(landmark.shaded == Some(true));
    }
    let start = Instant::now();
    let mut rows = Vec::new();
    for (&(kind, file), &(count, shaded)) in &files {
        let FarCopy {
            parts,
            effect,
            card,
            ..
        } = baker.far_copy(kind, file).unwrap_or_else(|e| {
            println!("unreadable: {file}: {e:#}");
            FarCopy::default()
        });
        let tall = card.as_ref().map(|c| c.height() * largest[file]);
        if detail && kind == Kind::Model {
            let crown = benilla_farview::card::crown_share(&parts);
            println!("crown {crown:.2} card {} {file}", card.is_some());
        }
        if let (Some(card), Some(folder)) = (&card, cards) {
            std::fs::create_dir_all(folder)?;
            let name = file.rsplit('\\').next().unwrap_or(file);
            // Over a grey ground, as a level's test shows it: a texel under the key is air.
            let rgb: Vec<u8> = card.levels[0]
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| {
                    if p[3] >= 128 {
                        [p[0], p[1], p[2]]
                    } else {
                        [96, 96, 104]
                    }
                })
                .collect();
            let edge = benilla_farview::card::EDGE;
            write_png(&folder.join(format!("{name}.png")), &rgb, edge, edge)?;
        }
        let triangles: usize = parts.iter().map(|p| p.indices.len() / 3).sum();
        let draws: Vec<String> = parts
            .iter()
            .map(|p| {
                format!(
                    "{:7} triangles  {:?} {:?}{}{}  {}",
                    p.indices.len() / 3,
                    p.when,
                    p.draw.blend,
                    if p.draw.two_sided { " two-sided" } else { "" },
                    if p.draw.unlit { " unlit" } else { "" },
                    p.draw.texture.as_deref().unwrap_or("(flat)")
                )
            })
            .collect();
        rows.push((
            count * triangles,
            count,
            shaded,
            parts.len(),
            triangles,
            kind,
            file,
            draws,
            effect.at(largest[file]),
            tall,
        ));
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0).then(a.6.cmp(b.6)));
    println!("placed  shaded  draws  triangles  effect  card  file");
    for (_, count, shaded, parts, triangles, kind, file, draws, effect, tall) in &rows {
        let kind = match kind {
            Kind::Model => "model",
            Kind::Building => "building",
        };
        let card = tall.map_or("   -".to_string(), |t| format!("{t:4.0}"));
        println!(
            "{count:6}  {shaded:6}  {parts:5}  {triangles:9}  {effect:6.1}  {card}  {kind} {file}"
        );
        for draw in draws.iter().filter(|_| detail) {
            println!("                {draw}");
        }
    }
    println!(
        "{tiles} tiles read in {read:.1} s, {} far copies made in {:.1} s",
        rows.len(),
        start.elapsed().as_secs_f32()
    );
    println!(
        "{} landmarks of {} files: {} draws, {} triangles; {} landmarks of {} files have a card",
        placed.len(),
        rows.len(),
        rows.iter().map(|r| r.1 * r.3).sum::<usize>(),
        rows.iter().map(|r| r.0).sum::<usize>(),
        rows.iter()
            .filter(|r| r.9.is_some())
            .map(|r| r.1)
            .sum::<usize>(),
        rows.iter().filter(|r| r.9.is_some()).count(),
    );
    Ok(())
}

fn one_tile(map: &str, id: ring::TileId, out: &Path) -> Result<()> {
    let mut baker = Baker::new(archives()?);
    let mut timed = |want| -> Result<FarTile> {
        let start = Instant::now();
        let tile = baker.tile(map, id, want)?;
        println!("{want:?} in {:.0} ms", start.elapsed().as_secs_f32() * 1e3);
        Ok(tile)
    };
    let tile = timed(Want {
        level: None,
        picture: Some(512),
        water: true,
        landmarks: false,
    })?;
    let pictures = tile.pictures.context("the pictures were asked for")?;
    for (level, e) in LEVEL_ERRORS.into_iter().enumerate() {
        let want = Want {
            level: Some(level),
            picture: None,
            water: false,
            landmarks: false,
        };
        let mesh = timed(want)?.mesh.context("the mesh was asked for")?;
        println!(
            "level of {e:>5} yd: {} triangles, {} of them skirts",
            mesh.triangle_count(),
            (mesh.indices.len() - mesh.surface_indices) / 3
        );
    }
    println!(
        "heights {:.0} to {:.0}, {} water quads, {} doodads, {} buildings, {} KiB of pictures",
        tile.height_range.0,
        tile.height_range.1,
        tile.water.len(),
        tile.doodads.len(),
        tile.wmos.len(),
        pictures.bytes() >> 10
    );
    std::fs::create_dir_all(out)?;
    let name = format!("{map}_{}_{}", id.0, id.1);
    save(&pictures.colour, &out.join(format!("{name}_colour.png")))?;
    if let Some(glow) = &pictures.glow {
        save(glow, &out.join(format!("{name}_glow.png")))?;
    }
    save(&pictures.shading, &out.join(format!("{name}_shading.png")))
}

fn save(pic: &Picture, path: &Path) -> Result<()> {
    let rgb: Vec<u8> = pic.levels[0]
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    write_png(path, &rgb, pic.size, pic.size)
}

fn write_png(path: &Path, rgb: &[u8], width: usize, height: usize) -> Result<()> {
    image::save_buffer(
        path,
        rgb,
        width as u32,
        height as u32,
        image::ExtendedColorType::Rgb8,
    )
    .with_context(|| format!("writing {}", path.display()))
}

fn draw_view(view: &View) -> Result<()> {
    let chain = archives()?;
    let at = [view.at.0, view.at.1];
    let all = ring::tiles_within(at, view.horizon + ring::RING_MARGIN);
    let home = all.first().context("the point is off the map")?.1;
    let finest = Want {
        level: Some(0),
        picture: None,
        water: false,
        landmarks: false,
    };
    let under = Baker::new(chain.clone()).tile(&view.map, home, finest)?;
    let ground = height_at(&under, home, at).context("no ground under the point")?;
    let eye = [at[0], at[1], ground.max(0.0) + view.eye_up];
    let camera = Camera::new(eye, view.bearing, view.pitch);
    let mut canvas = Canvas::new(1600, 900, view.fov, SKY);
    let knee = ring::haze_knee(view.horizon, view.farclip);
    let ramp = ring::far_fog(view.zone_fog, view.fog_start, 1.0, knee);
    let fog = |rgb: [f32; 3], depth: f32| {
        if view.zone_fog <= 0.0 {
            return rgb;
        }
        let clear = ring::far_visibility(depth, ramp, knee, view.horizon);
        [0, 1, 2].map(|i| SKY[i] + (rgb[i] - SKY[i]) * clear)
    };
    let len = SUN.iter().map(|v| v * v).sum::<f32>().sqrt();

    let start = Instant::now();
    let wants: Vec<Want> = all
        .iter()
        .map(|&(d, _)| {
            let d = ring::drawn_distance(d, view.farclip);
            Want {
                level: Some(ring::mesh_level(d, None)),
                picture: Some(ring::picture_size(d, None)),
                water: true,
                landmarks: false,
            }
        })
        .collect();
    let baked = bake_all(&chain, &view.map, &all, &wants)?;
    let spent = start.elapsed().as_secs_f32();
    let (mut tiles, mut triangles, mut pictures, mut water) = (0, 0, 0, 0);
    let mut per_level = [(0usize, 0usize); LEVEL_ERRORS.len()];
    for (((_, id), want), tile) in all.into_iter().zip(wants).zip(baked) {
        let Some(FarTile {
            mesh: Some(mesh),
            pictures: Some(pics),
            water: quads,
            ..
        }) = tile
        else {
            continue;
        };
        // The client leaves a tile that lies whole inside its wall to the detailed world.
        if ring::reaches_wall(at, id, view.farclip) {
            let level = &mut per_level[want.level.unwrap_or(0)];
            level.0 += 1;
            level.1 += mesh.triangle_count();
            tiles += 1;
            triangles += mesh.triangle_count();
            pictures += pics.bytes();
            water += quads.len();
        }
        let vertices: Vec<Vertex> = mesh
            .vertices
            .iter()
            .map(|&(r, c, h)| Vertex {
                at: [
                    MAP_CENTER - id.1 as f32 * TILE_SIZE - f32::from(r) * lattice::STEP,
                    MAP_CENTER - id.0 as f32 * TILE_SIZE - f32::from(c) * lattice::STEP,
                    h,
                ],
                uv: [c, r].map(|v| f32::from(v) / (lattice::N - 1) as f32),
            })
            .collect();
        canvas.draw(&camera, &vertices, &mesh.indices, &|f: Fragment| {
            let c = sample(&pics.colour, f.uv, f.footprint, TILE_SIZE);
            let s = sample(&pics.shading, f.uv, f.footprint, TILE_SIZE);
            let sun = (0..3)
                .map(|i| (s[i] * 2.0 - 1.0) * SUN[i] / len)
                .sum::<f32>()
                .max(0.0);
            let shadow = 0.3 * s[3] + 0.7;
            let glow = pics
                .glow
                .as_ref()
                .map_or([0.0; 4], |glow| sample(glow, f.uv, f.footprint, TILE_SIZE));
            let lit = [0, 1, 2].map(|i| {
                (c[i] * (AMBIENT[i] + DIFFUSE[i] * sun).min(1.0) + glow[i]).min(1.0) * shadow
            });
            fog(lit, f.depth)
        });
        for quad in &quads {
            let rgb = match quad.kind {
                LiquidKind::Magma | LiquidKind::Slime => [0.85, 0.35, 0.08],
                LiquidKind::Ocean => [0.10, 0.22, 0.33],
                _ => [0.16, 0.28, 0.32],
            };
            let corners = quad.corners.map(|at| Vertex { at, uv: [0.0; 2] });
            canvas.draw(&camera, &corners, &[0, 1, 2, 0, 2, 3], &|f| {
                fog(rgb, f.depth)
            });
        }
    }
    write_png(&view.out, &canvas.bytes(), canvas.width, canvas.height)?;
    println!(
        "{}: eye {:.0} yd up on ground at {ground:.0}; {tiles} tiles, {triangles} triangles, \
         {water} water quads, {} MiB of pictures; read and baked in {spent:.1} s on {THREADS} \
         threads",
        view.out.display(),
        eye[2],
        pictures >> 20,
    );
    for ((tiles, triangles), e) in per_level.iter().zip(LEVEL_ERRORS) {
        println!("  level of {e:>5} yd: {tiles} tiles, {triangles} triangles");
    }
    Ok(())
}

/// Threads a view is baked on.
const THREADS: usize = 6;

/// The tiles of a ring in its order, `None` where the map has none.
fn bake_all(
    chain: &Arc<Chain>,
    map: &str,
    ring: &[(f32, ring::TileId)],
    wants: &[Want],
) -> Result<Vec<Option<FarTile>>> {
    let next = AtomicUsize::new(0);
    let mut out: Vec<Option<FarTile>> = ring.iter().map(|_| None).collect();
    std::thread::scope(|scope| -> Result<()> {
        let workers: Vec<_> = (0..THREADS)
            .map(|_| {
                scope.spawn(|| -> Result<Vec<(usize, FarTile)>> {
                    let mut baker = Baker::new(chain.clone());
                    let mut done = Vec::new();
                    loop {
                        let at = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&(_, id)) = ring.get(at) else {
                            return Ok(done);
                        };
                        if let Ok(tile) = baker.tile(map, id, wants[at]) {
                            done.push((at, tile));
                        }
                    }
                })
            })
            .collect();
        for worker in workers {
            for (at, tile) in worker.join().expect("a bake thread panicked")? {
                out[at] = Some(tile);
            }
        }
        Ok(())
    })?;
    Ok(out)
}

/// The finest mesh's nearest vertex height under a point of its tile.
fn height_at(tile: &FarTile, id: ring::TileId, at: [f32; 2]) -> Option<f32> {
    let north = MAP_CENTER - id.1 as f32 * TILE_SIZE;
    let west = MAP_CENTER - id.0 as f32 * TILE_SIZE;
    let (r, c) = (
        (north - at[0]) / lattice::STEP,
        (west - at[1]) / lattice::STEP,
    );
    let mesh = tile.mesh.as_ref()?;
    mesh.vertices[..mesh.surface_vertices]
        .iter()
        .min_by(|a, b| {
            let d = |v: &(u16, u16, f32)| (f32::from(v.0) - r).hypot(f32::from(v.1) - c);
            d(a).total_cmp(&d(b))
        })
        .map(|v| v.2)
}
