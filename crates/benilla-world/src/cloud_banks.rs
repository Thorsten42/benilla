//! tortoise: seas of cloud round the highest peaks (`cloudBanks`). The reference has a flat sky of
//! cloud and nothing between it and the land.
//!
//! Deviation (tortoise, because the far view shows whole mountains and the original sky passes
//! behind them): each of [`PEAKS`] wears one bank, a volume the fragment stage marches through a
//! noise texture at a part of the picture's size ([`part_size`]) and then lays over the frame,
//! after the upscaler and before the glow. It is lit from the sun or moon, takes its colours from
//! the hour's light and sky, swells and sinks in rain, and thins out where its mountain is no
//! longer drawn ([`shown`]). Off, nothing here runs. As the sunbeams it reads the frame's depth, so it
//! needs multisampling off. `$WOW_CLOUDS=1` draws the banks for the session, `$WOW_CLOUD_TIME`
//! (seconds) pins the moment they drift to.

use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_resource::binding_types::{
    sampler, texture_2d, texture_3d, texture_depth_2d, uniform_buffer_sized,
};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::view::{ExtractedView, Msaa, ViewDepthStencilTexture, ViewTarget};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};

use benilla_assets::coords::wow_to_bevy;

use crate::ffx_glow::{FfxGlow, FfxState};
use crate::lighting::WowLighting;
use crate::view::ViewDistance;

/// The most banks one frame marches, the nearest of them.
const MAX_BANKS: usize = 4;
/// The uniform's `f32`s before the banks: a `mat4x4` and ten `vec4`.
const HEAD: usize = 56;
const FLOATS: usize = HEAD + MAX_BANKS * 8;
const BYTES: u64 = (FLOATS * 4) as u64;
/// The noise volume's edge, in texels.
const NOISE: usize = 64;

/// A bank and the peak that wears it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bank {
    map: u32,
    /// The middle, in the game's yards; `z` is the bank's foot.
    at: [f32; 3],
    /// Half its width, and its height.
    wide: f32,
    high: f32,
    /// Dark smoke with fire under it, in place of cloud.
    smoke: bool,
}

const fn bank(map: u32, at: [f32; 3], wide: f32, high: f32) -> Bank {
    Bank {
        map,
        at,
        wide,
        high,
        smoke: false,
    }
}

/// The peaks that stand highest over the land round them, read off the map's own heights, each
/// with its foot under the summit so that the top stands clear.
const PEAKS: [Bank; 9] = [
    // Blackrock Mountain, 897 yards.
    Bank {
        smoke: true,
        ..bank(0, [-7500.0, -1130.0, 330.0], 560.0, 150.0)
    },
    // Ironforge's mountain, 896.
    bank(0, [-4767.0, -1033.0, 690.0], 520.0, 120.0),
    // Dun Morogh's west, 678.
    bank(0, [-5167.0, 767.0, 550.0], 420.0, 85.0),
    // Grim Batol, 584.
    bank(0, [-3833.0, -3500.0, 355.0], 520.0, 105.0),
    // Hyjal, 1,971, and the World Tree above it.
    bank(1, [5462.0, -3450.0, 1690.0], 1600.0, 330.0),
    // Winterspring's south, 1,153, and Frostsaber Rock, 1,062.
    bank(1, [7300.0, -3467.0, 930.0], 560.0, 130.0),
    bank(1, [8167.0, -4367.0, 890.0], 480.0, 110.0),
    // The Stonetalon Mountains, 584, and Stonetalon Peak, 530.
    bank(1, [600.0, -200.0, 400.0], 560.0, 110.0),
    bank(1, [2367.0, 1833.0, 390.0], 480.0, 90.0),
];

/// How much of a bank `away` yards off is drawn when the land is drawn to `reach`: all of it well
/// before that and nothing past it, so no cloud hangs where its mountain is gone.
fn shown(away: f32, reach: f32) -> f32 {
    ((reach - away) / (0.15 * reach).max(1.0)).clamp(0.0, 1.0)
}

/// The nearest banks of `map` an eye at `eye` sees, nearest first, with how much of each.
fn seen(map: u32, eye: Vec3, reach: f32) -> Vec<(Bank, f32)> {
    let away = |b: &Bank| wow_to_bevy(b.at).distance(eye);
    let mut out: Vec<_> = PEAKS
        .iter()
        .filter(|b| b.map == map)
        .map(|b| (*b, shown(away(b), reach)))
        .filter(|(_, share)| *share > 0.0)
        .collect();
    out.sort_by(|a, b| away(&a.0).total_cmp(&away(&b.0)));
    out.truncate(MAX_BANKS);
    out
}

/// The size a bank is marched at: a quarter of the picture's, within bounds that keep its edges
/// on a small picture and its cost on a large one.
fn part_size(picture: UVec2) -> UVec2 {
    let wide = (picture.x / 4).clamp(480, 960).min(picture.x.max(8));
    UVec2::new(wide, (wide * picture.y / picture.x.max(1)).max(8))
}

/// The matrix from the picture to the way a pixel looks, with the eye at the origin: thousands of
/// yards out, a point just before the eye rounds so coarsely that whole columns of pixels would
/// look the same way.
fn ray_from_clip(clip_from_view: Mat4, turn: Quat) -> Mat4 {
    (clip_from_view * Mat4::from_quat(turn.inverse())).inverse()
}

/// What the pass takes of the main world's frame.
#[derive(Resource, Clone, Copy, Default)]
struct BanksFrame {
    on: bool,
    map: u32,
    /// How far the land is drawn, in yards.
    reach: f32,
    to_sun: Vec3,
    storm: f32,
    time: f32,
    day: [f32; 3],
    ambient: [f32; 3],
    /// The game's own sky clouds: toward the sun, their slopes, their base.
    cloud: [[f32; 3]; 3],
    low_sky: [f32; 3],
    high_sky: [f32; 3],
}

/// Takes the frame's light and settings over as it is extracted. None under water and none for a
/// ghost, whose worlds are veiled.
#[allow(clippy::too_many_arguments)]
fn extract(
    mut out: ResMut<BanksFrame>,
    light: Extract<Option<Res<WowLighting>>>,
    view: Extract<Option<Res<ViewDistance>>>,
    horizon: Extract<Option<Res<crate::far_view::Horizon>>>,
    map: Extract<Option<Res<crate::world_map::CurrentMap>>>,
    viewer: Extract<Option<Res<crate::view::Viewer>>>,
    eye: Extract<crate::liquid::EyeLiquid<'static>>,
    time: Extract<Res<Time>>,
) {
    static AT: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    let (Some(l), Some(view), Some(map)) = (light.as_ref(), view.as_ref(), map.as_ref()) else {
        out.on = false;
        return;
    };
    let veiled = viewer.as_ref().is_some_and(|v| v.ghost) || eye.submersion().any();
    *out = BanksFrame {
        on: view.cloud_banks && !veiled,
        map: map.0,
        reach: horizon
            .as_ref()
            .and_then(|h| h.distance())
            .unwrap_or(0.0)
            .max(view.farclip),
        to_sun: l.cloud_glow_dir.normalize_or_zero(),
        storm: l.storm_bcc,
        time: AT
            .get_or_init(|| std::env::var("WOW_CLOUD_TIME").ok()?.parse().ok())
            .unwrap_or_else(|| time.elapsed_secs()),
        day: l.diffuse,
        ambient: l.ambient,
        cloud: l.cloud_colors,
        low_sky: l.sky[4],
        high_sky: l.sky[2],
    };
}

fn hash(x: i32, y: i32, z: i32, k: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f)
        ^ k.wrapping_mul(0x9e37_79b9);
    h = (h ^ (h >> 15)).wrapping_mul(0x2c1b_3c6d);
    h = (h ^ (h >> 12)).wrapping_mul(0x297a_2d39);
    ((h ^ (h >> 15)) >> 8) as f32 / 16_777_216.0
}

/// Gradient noise that repeats every `n` cells, about -1 to 1.
fn gradient(p: Vec3, n: i32, k: u32) -> f32 {
    let (c, f) = (p.floor(), p - p.floor());
    let s = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let mut sum = 0.0;
    for i in 0..8 {
        let o = Vec3::new((i & 1) as f32, (i >> 1 & 1) as f32, (i >> 2) as f32);
        let q = (c + o).as_ivec3();
        let (x, y, z) = (q.x.rem_euclid(n), q.y.rem_euclid(n), q.z.rem_euclid(n));
        let g = Vec3::new(
            hash(x, y, z, k) - 0.5,
            hash(x, y, z, k + 1) - 0.5,
            hash(x, y, z, k + 2) - 0.5,
        )
        .normalize_or_zero();
        let w = (Vec3::ONE - o) + (o * 2.0 - Vec3::ONE) * s;
        sum += g.dot(f - o) * w.x * w.y * w.z;
    }
    sum * 1.4
}

/// One less the way to the nearest of scattered points: rounded heaps, repeating every `n` cells.
fn heaps(p: Vec3, n: i32, k: u32) -> f32 {
    let c = p.floor().as_ivec3();
    let mut near = 9.0f32;
    for i in 0..27 {
        let q = c + IVec3::new(i % 3 - 1, i / 3 % 3 - 1, i / 9 - 1);
        let (x, y, z) = (q.x.rem_euclid(n), q.y.rem_euclid(n), q.z.rem_euclid(n));
        let at =
            q.as_vec3() + Vec3::new(hash(x, y, z, k), hash(x, y, z, k + 1), hash(x, y, z, k + 2));
        near = near.min(at.distance_squared(p));
    }
    1.0 - near.sqrt().min(1.0)
}

/// The noise volume: red soft swells, green rounded heaps, both of three sizes. It repeats.
fn noise() -> Vec<u8> {
    let mut out = Vec::with_capacity(NOISE * NOISE * NOISE * 2);
    for z in 0..NOISE {
        for y in 0..NOISE {
            for x in 0..NOISE {
                let p = Vec3::new(x as f32, y as f32, z as f32) / NOISE as f32;
                let (mut soft, mut heap) = (0.0, 0.0);
                for (n, w) in [(4, 0.6), (8, 0.27), (16, 0.13)] {
                    soft += w * gradient(p * n as f32, n, n as u32 * 7);
                    heap += w * heaps(p * n as f32, n, n as u32 * 11);
                }
                out.push(((soft * 0.75 + 0.5).clamp(0.0, 1.0) * 255.0) as u8);
                out.push((heap.clamp(0.0, 1.0) * 255.0) as u8);
            }
        }
    }
    out
}

/// The noise volume on the graphics chip, made the first time banks are drawn.
#[derive(Resource)]
struct BankNoise(TextureView);

fn upload_noise(device: &RenderDevice, queue: &RenderQueue) -> BankNoise {
    let size = Extent3d {
        width: NOISE as u32,
        height: NOISE as u32,
        depth_or_array_layers: NOISE as u32,
    };
    let texture = device.create_texture_with_data(
        queue,
        &TextureDescriptor {
            label: Some("cloud_banks_noise"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D3,
            format: TextureFormat::Rg8Unorm,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        },
        TextureDataOrder::default(),
        &noise(),
    );
    BankNoise(texture.create_view(&default()))
}

/// The layouts, the sampler and the two pipelines, built at startup so nothing compiles in play.
#[derive(Resource)]
struct BankPipelines {
    layout_march: BindGroupLayoutDescriptor,
    layout_lay: BindGroupLayoutDescriptor,
    sampler: Sampler,
    march: CachedRenderPipelineId,
    lay: CachedRenderPipelineId,
}

#[derive(Component)]
struct BankTextures {
    part: CachedTexture,
    uniform: Buffer,
}

fn init_pipelines(
    mut commands: Commands,
    device: Res<RenderDevice>,
    fullscreen: Res<FullscreenShader>,
    assets: Res<AssetServer>,
    cache: Res<PipelineCache>,
) {
    let shader: Handle<Shader> = assets.load("embedded://benilla_world/shaders/cloud_banks.wesl");
    let uniform = uniform_buffer_sized(false, std::num::NonZero::new(BYTES));
    let layout_march = BindGroupLayoutDescriptor::new(
        "cloud_banks_march",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_depth_2d(),
                uniform,
                texture_3d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
            ),
        ),
    );
    let layout_lay = BindGroupLayoutDescriptor::new(
        "cloud_banks_lay",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            (
                (0, texture_depth_2d()),
                (1, uniform),
                (
                    4,
                    texture_2d(TextureSampleType::Float { filterable: false }),
                ),
            ),
        ),
    );
    let repeat = AddressMode::Repeat;
    let sampler = device.create_sampler(&SamplerDescriptor {
        min_filter: FilterMode::Linear,
        mag_filter: FilterMode::Linear,
        address_mode_u: repeat,
        address_mode_v: repeat,
        address_mode_w: repeat,
        ..default()
    });
    let pipeline =
        |label: &'static str, layout: &BindGroupLayoutDescriptor, blend| RenderPipelineDescriptor {
            label: Some(label.into()),
            layout: vec![layout.clone()],
            vertex: fullscreen.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: shader.clone(),
                shader_defs: vec![],
                entry_point: Some(label.into()),
                targets: vec![Some(ColorTargetState {
                    format: TextureFormat::Rgba16Float,
                    blend,
                    write_mask: ColorWrites::ALL,
                })],
                constants: Vec::new(),
            }),
            ..default()
        };
    // Laid over the frame, its colour already weighted; the frame's alpha stays its own.
    let over = BlendState {
        color: BlendComponent {
            src_factor: BlendFactor::One,
            dst_factor: BlendFactor::OneMinusSrcAlpha,
            operation: BlendOperation::Add,
        },
        alpha: BlendComponent {
            src_factor: BlendFactor::Zero,
            dst_factor: BlendFactor::One,
            operation: BlendOperation::Add,
        },
    };
    let march = cache.queue_render_pipeline(pipeline("fs_march", &layout_march, None));
    let lay = cache.queue_render_pipeline(pipeline("fs_lay", &layout_lay, Some(over)));
    commands.insert_resource(BankPipelines {
        layout_march,
        layout_lay,
        sampler,
        march,
        lay,
    });
}

/// Gives each world view its small target and its uniform while there are banks to draw.
#[allow(clippy::type_complexity)]
fn prepare(
    mut commands: Commands,
    mut textures: ResMut<TextureCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    frame: Res<BanksFrame>,
    made: Option<Res<BankNoise>>,
    views: Query<(Entity, &ExtractedCamera, &FfxGlow, Option<&BankTextures>)>,
) {
    if !frame.on {
        return;
    }
    if made.is_none() {
        commands.insert_resource(upload_noise(&device, &queue));
    }
    for (entity, camera, glow, had) in &views {
        let (FfxState::Player, Some(size)) = (&glow.state, camera.physical_viewport_size) else {
            continue;
        };
        let size = part_size(size);
        let part = textures.get(
            &device,
            TextureDescriptor {
                label: Some("cloud_banks_part"),
                size: Extent3d {
                    width: size.x,
                    height: size.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: TextureFormat::Rgba16Float,
                usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            },
        );
        if had.is_some_and(|t| t.part.texture.id() == part.texture.id()) {
            continue;
        }
        let uniform = had.map_or_else(
            || {
                device.create_buffer(&BufferDescriptor {
                    label: Some("cloud_banks_uniform"),
                    size: BYTES,
                    usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            },
            |t| t.uniform.clone(),
        );
        commands
            .entity(entity)
            .insert(BankTextures { part, uniform });
    }
}

/// What the pass reads of a world view.
type BankView = (
    &'static ViewTarget,
    &'static ViewDepthStencilTexture,
    &'static BankTextures,
    &'static ExtractedView,
    &'static Msaa,
    Option<&'static crate::fsr::FsrState>,
);

/// `PostProcess`, before the glow: the march into the small target, then that laid over the frame
/// the glow reads, the upscaled image where the upscaler has written one. Not on a held frame of
/// frame generation, which draws no world: the banks would land a second time.
#[allow(clippy::too_many_arguments)]
fn cloud_banks_pass(
    view: ViewQuery<BankView>,
    frame: Res<BanksFrame>,
    noise: Option<Res<BankNoise>>,
    held: Option<Res<crate::fsr::FsrHeld>>,
    pipelines: Option<Res<BankPipelines>>,
    cache: Res<PipelineCache>,
    queue: Res<RenderQueue>,
    mut render_context: RenderContext,
) {
    let (Some(noise), Some(pipelines)) = (noise, pipelines) else {
        return;
    };
    if !frame.on || held.is_some_and(|h| h.0) {
        return;
    }
    let (target, depth, textures, view, msaa, fsr) = view.into_inner();
    if msaa.samples() > 1
        || target.main_texture_format() != TextureFormat::Rgba16Float
        || !depth
            .texture()
            .usage()
            .contains(TextureUsages::TEXTURE_BINDING)
    {
        return;
    }
    let (Some(march), Some(lay)) = (
        cache.get_render_pipeline(pipelines.march),
        cache.get_render_pipeline(pipelines.lay),
    ) else {
        return;
    };
    let eye = view.world_from_view.translation();
    let turn = view.world_from_view.rotation();
    let toward = turn * Vec3::NEG_Z;
    let banks = seen(frame.map, eye, frame.reach);
    if banks.is_empty() {
        return;
    }
    let mut u = [0.0f32; FLOATS];
    u[0..16].copy_from_slice(&ray_from_clip(view.clip_from_view, turn).to_cols_array());
    u[16..20].copy_from_slice(&[eye.x, eye.y, eye.z, view.clip_from_view.w_axis.z]);
    u[20..24].copy_from_slice(&[toward.x, toward.y, toward.z, banks.len() as f32]);
    u[24..28].copy_from_slice(&[frame.to_sun.x, frame.to_sun.y, frame.to_sun.z, frame.storm]);
    for (i, c) in [
        frame.day,
        frame.ambient,
        frame.cloud[0],
        frame.cloud[1],
        frame.cloud[2],
        frame.low_sky,
        frame.high_sky,
    ]
    .iter()
    .enumerate()
    {
        u[28 + 4 * i..31 + 4 * i].copy_from_slice(c);
    }
    u[31] = frame.time;
    for (i, (b, share)) in banks.iter().enumerate() {
        let p = wow_to_bevy(b.at);
        let smoke = f32::from(u8::from(b.smoke));
        u[HEAD + 8 * i..HEAD + 8 * i + 8]
            .copy_from_slice(&[p.x, p.y, p.z, b.wide, b.high, smoke, *share, 0.0]);
    }
    queue.write_buffer(&textures.uniform, 0, bytemuck::cast_slice(&u));

    let device = render_context.render_device().clone();
    let march_bind = device.create_bind_group(
        "cloud_banks_march",
        &cache.get_bind_group_layout(&pipelines.layout_march),
        &BindGroupEntries::sequential((
            depth.attachment.depth_stencil_views().attachment_view(),
            textures.uniform.as_entire_binding(),
            &noise.0,
            &pipelines.sampler,
        )),
    );
    let lay_bind = device.create_bind_group(
        "cloud_banks_lay",
        &cache.get_bind_group_layout(&pipelines.layout_lay),
        &BindGroupEntries::with_indices((
            (0, depth.attachment.depth_stencil_views().attachment_view()),
            (1, textures.uniform.as_entire_binding()),
            (4, &textures.part.default_view),
        )),
    );
    let diagnostics = render_context.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let onto = fsr
        .and_then(|f| f.output())
        .unwrap_or(target.main_texture_view());
    let part = &textures.part.default_view;
    for (label, pipeline, bind, dst, load) in [
        (
            "cloud_banks_march",
            march,
            &march_bind,
            part,
            LoadOp::Clear(default()),
        ),
        ("cloud_banks_lay", lay, &lay_bind, onto, LoadOp::Load),
    ] {
        let mut pass = render_context
            .command_encoder()
            .begin_render_pass(&RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: dst,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load,
                        store: StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
        let span = diagnostics.pass_span(&mut pass, label);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, bind, &[]);
        pass.draw(0..3, 0..1);
        span.end(&mut pass);
    }
}

pub(crate) struct CloudBanksPlugin;

impl Plugin for CloudBanksPlugin {
    fn build(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<BanksFrame>()
            .add_systems(ExtractSchedule, extract)
            .add_systems(RenderStartup, init_pipelines)
            .add_systems(Render, prepare.in_set(RenderSystems::PrepareResources))
            .add_systems(
                Core3d,
                cloud_banks_pass
                    .in_set(Core3dSystems::PostProcess)
                    .before(crate::ffx_glow::ffx_glow_pass),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bank thins out before the land's end and is gone past it.
    #[test]
    fn no_bank_hangs_where_its_mountain_is_not_drawn() {
        assert_eq!(shown(1000.0, 8000.0), 1.0);
        assert_eq!(shown(8000.0, 8000.0), 0.0);
        assert_eq!(shown(9000.0, 8000.0), 0.0);
        let half = shown(7400.0, 8000.0);
        assert!((half - 0.5).abs() < 1e-3, "{half}");
        // Behind the original's wall Blackrock's stays away from the Burning Steppes.
        let steppes = wow_to_bevy([-8050.0, -2100.0, 145.0]);
        assert!(seen(0, steppes, 777.0).is_empty());
        assert_eq!(seen(0, steppes, 8000.0)[0].0, PEAKS[0]);
    }

    /// Only the map's own banks, the nearest first, and never more than the shader holds.
    #[test]
    fn the_nearest_banks_of_the_map_are_seen() {
        for map in [0, 1, 30] {
            let eye = wow_to_bevy([6000.0, -3000.0, 1500.0]);
            let got = seen(map, eye, 1.0e6);
            assert!(got.len() <= MAX_BANKS);
            assert!(got.iter().all(|(b, share)| b.map == map && *share == 1.0));
            let away: Vec<f32> = got
                .iter()
                .map(|(b, _)| wow_to_bevy(b.at).distance(eye))
                .collect();
            assert!(away.is_sorted(), "{away:?}");
        }
        assert!(seen(30, Vec3::ZERO, 1.0e6).is_empty());
    }

    /// The march's size keeps the picture's shape and stays within its bounds.
    #[test]
    fn the_part_is_a_quarter_within_bounds() {
        assert_eq!(part_size(UVec2::new(2880, 1800)), UVec2::new(720, 450));
        assert_eq!(part_size(UVec2::new(5120, 3200)), UVec2::new(960, 600));
        assert_eq!(part_size(UVec2::new(1056, 660)), UVec2::new(480, 300));
        assert_eq!(part_size(UVec2::new(300, 200)), UVec2::new(300, 200));
    }

    /// Each pixel looks its own way, and the middle one where the eye does.
    #[test]
    fn every_pixel_looks_its_own_way() {
        let proj = bevy::math::proj::perspective_infinite_reverse(1.0, 1.6, 0.2);
        let turn = Quat::from_euler(EulerRot::YXZ, 2.1, 0.25, 0.0);
        let m = ray_from_clip(proj, turn);
        let ray = |x: f32, y: f32| {
            let far = m * Vec4::new(x, y, 1.0, 1.0);
            (far.truncate() / far.w).normalize()
        };
        assert!((ray(0.0, 0.0) - turn * Vec3::NEG_Z).length() < 1e-4);
        let step = 2.0 / 2880.0;
        let turns: Vec<f32> = (0..40)
            .map(|i| {
                ray(0.5 + step * i as f32, 0.3).distance(ray(0.5 + step * (i + 1) as f32, 0.3))
            })
            .collect();
        let (lo, hi) = turns
            .iter()
            .fold((9.0f32, 0.0f32), |(l, h), v| (l.min(*v), h.max(*v)));
        assert!(lo > 0.8 * hi && lo > 1e-4, "{lo} {hi}");
    }

    /// The noise runs on over its edge, so a bank shows no seam, and it uses its range.
    #[test]
    fn the_noise_repeats_and_varies() {
        for p in [Vec3::new(0.3, 1.7, 2.2), Vec3::new(3.9, 0.1, 3.5)] {
            let over = p + Vec3::new(4.0, -4.0, 8.0);
            assert!((gradient(p, 4, 7) - gradient(over, 4, 7)).abs() < 1e-4);
            assert!((heaps(p, 4, 7) - heaps(over, 4, 7)).abs() < 1e-4);
        }
        let n = noise();
        assert_eq!(n.len(), NOISE * NOISE * NOISE * 2);
        for k in 0..2 {
            let (lo, hi) = n
                .iter()
                .skip(k)
                .step_by(2)
                .fold((255, 0), |(l, h), v| (l.min(*v), h.max(*v)));
            assert!(lo < 90 && hi > 160, "{lo} {hi}");
        }
    }
}
