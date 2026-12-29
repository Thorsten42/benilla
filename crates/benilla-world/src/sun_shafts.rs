//! tortoise: sunbeams. Where land, trees and houses stand before the sun, its light falls past
//! them in shafts, while the `sunShafts` CVar is above 0. Three small passes on the world view,
//! after the upscaler and before the glow (`shaders/sun_shafts.wesl`): a march at a quarter of
//! the size that asks of each pixel how much open sky lies between it and the sun on the screen,
//! read off the frame's depth, a softening of that at the same size, and an add of it onto the
//! frame (the upscaled one, where there is one) in the sun's colour, which the glow then blurs
//! with the rest. At 0, the default, none runs and the frame is the reference's.
//!
//! The march reads a single-sampled depth: with `gxMultisample` above 1 there are no beams.
//!
//! The beams are strongest with the sun low, half as strong at noon, and gone with the sun under
//! the horizon, behind the eye, or behind a storm's clouds. The moon throws none.
//!
//! Deviation (tortoise, the `sunShafts` CVar): the reference draws no beams, because its fixed
//! pipeline has no pass that reads the frame's depth; its sun shows as a disc and a glare alone.
//!
//! The idea of marching a sky mask toward the sun on the screen is pkuzic's everwood graphics'
//! (`post/sun_shafts`); the code here is written for this renderer.

use bevy::core_pipeline::{Core3d, Core3dSystems, FullscreenShader};
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_resource::binding_types::{
    sampler, texture_2d, texture_depth_2d, uniform_buffer_sized,
};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::view::{ExtractedView, Msaa, ViewDepthStencilTexture, ViewTarget};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};

use crate::ffx_glow::{FfxGlow, FfxState};
use crate::lighting::WowLighting;

/// What a fully open way to the sun adds beside it at the setting's 1, of the sun's colour.
const FULL: f32 = 0.3;

/// The sine of the sun's height from which its beams are at full strength, and under which
/// (a little below the horizon, for its glow) they are gone.
const RISEN: f32 = 0.07;
const SET: f32 = -0.03;

/// The uniform's bytes: four `vec4` and a `mat4x4` (`sun_shafts.wesl`'s `Shafts`).
const UNIFORM_BYTES: u64 = 128;

/// The march's shape. The defaults are the look; a session can move them to try another
/// (`$WOW_SHAFT_FULL`, `$WOW_SHAFT_REACH`, `$WOW_SHAFT_DECAY`, `$WOW_SHAFT_SPREAD`,
/// `$WOW_SHAFT_SKY`).
#[derive(Clone, Copy)]
struct Dials {
    /// What a fully open way to the sun adds beside it, at the setting's 1.
    full: f32,
    /// How much of the way to the sun a pixel looks along.
    reach: f32,
    /// What each step further on counts, of the one before.
    decay: f32,
    /// How far from the sun on the screen the beams reach, in picture heights.
    spread: f32,
    /// What bare sky takes of the beams: they show on the land, the trees and the haze before
    /// the sun, and a sky that took them whole would only turn white round it.
    sky: f32,
}

impl Default for Dials {
    fn default() -> Self {
        Self {
            full: FULL,
            reach: 0.92,
            decay: 0.955,
            spread: 1.1,
            sky: 0.3,
        }
    }
}

impl Dials {
    fn session() -> Self {
        static DIALS: std::sync::OnceLock<Dials> = std::sync::OnceLock::new();
        *DIALS.get_or_init(|| {
            let dial = |name: &str, low: f32, high: f32, or: f32| {
                std::env::var(name)
                    .ok()
                    .and_then(|v| v.parse::<f32>().ok())
                    .filter(|v| v.is_finite())
                    .map_or(or, |v| v.clamp(low, high))
            };
            let d = Dials::default();
            Dials {
                full: dial("WOW_SHAFT_FULL", 0.0, 2.0, d.full),
                reach: dial("WOW_SHAFT_REACH", 0.2, 1.0, d.reach),
                decay: dial("WOW_SHAFT_DECAY", 0.8, 1.0, d.decay),
                spread: dial("WOW_SHAFT_SPREAD", 0.3, 3.0, d.spread),
                sky: dial("WOW_SHAFT_SKY", 0.0, 1.0, d.sky),
            }
        })
    }
}

fn smooth(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// What the passes need of the frame's light; all zero, they stand down.
#[derive(Resource, Clone, Copy, Default, PartialEq, Debug, ExtractResource)]
#[extract_app(bevy::render::RenderApp)]
pub(crate) struct SunShaftsFrame {
    /// Eye to sun, a unit vector.
    to_sun: Vec3,
    /// The beams' colour, the visible sun's tint.
    colour: [f32; 3],
    /// The setting times what the sun's height and the weather leave.
    strength: f32,
}

impl SunShaftsFrame {
    /// The frame's beams from its light and the setting (0 to 2).
    pub(crate) fn of(light: &WowLighting, setting: f32) -> Self {
        let to_sun = light.celestial_dir.normalize_or_zero();
        if setting <= 0.0 || to_sun == Vec3::ZERO {
            return Self::default();
        }
        // Low sun: long shafts through the trees. High sun: half, there is little before it.
        let height = smooth(SET, RISEN, to_sun.y) * (1.0 - 0.5 * smooth(0.35, 0.85, to_sun.y));
        // A storm's clouds take the sun away.
        let weather = 1.0 - smooth(0.0, 0.6, light.storm_bcc);
        let strength = setting.min(2.0) * height * weather;
        if strength <= 0.0 {
            return Self::default();
        }
        Self {
            to_sun,
            colour: light.celestial_tint,
            strength,
        }
    }
}

/// Where the sun stands on a view's picture (uv, y down) and how much of the strength the view
/// leaves: nothing with the sun behind the eye, less as it leaves the picture's edge, since the
/// march looks along the screen and knows nothing of what lies beside it.
fn on_screen(clip_from_world: Mat4, eye: Vec3, to_sun: Vec3) -> Option<(Vec2, f32)> {
    let clip = clip_from_world * (eye + to_sun * 1000.0).extend(1.0);
    if clip.w <= 1.0e-4 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    let uv = Vec2::new(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    // How far outside the picture, in pictures.
    let out = (uv - uv.clamp(Vec2::ZERO, Vec2::ONE)).length();
    let keep = 1.0 - smooth(0.0, 0.6, out);
    (keep > 0.0).then_some((uv, keep))
}

/// The two layouts and the three pipelines, built once at startup, so none compiles in play.
#[derive(Resource)]
struct ShaftPipelines {
    layout_march: BindGroupLayoutDescriptor,
    /// The softening's too: it reads a picture as the add does.
    layout_add: BindGroupLayoutDescriptor,
    sampler: Sampler,
    march: CachedRenderPipelineId,
    soft: CachedRenderPipelineId,
    add: CachedRenderPipelineId,
}

/// One world view's quarter-size beams, as marched and as softened, and its uniform.
#[derive(Component)]
struct ShaftTextures {
    rays: CachedTexture,
    soft: CachedTexture,
    uniform: Buffer,
}

/// The beams' light and the open sky's share, half floats.
const RAYS_FORMAT: TextureFormat = TextureFormat::Rg16Float;

/// The pixels of a picture `size` that lie within the beams' circle round the sun at `uv`
/// (`spread` picture heights, `aspect` the picture's width over its height), as a scissor's
/// corner and size with `margin` pixels to spare; `None` where the circle misses the picture.
fn lit_part(uv: Vec2, spread: f32, aspect: f32, size: UVec2, margin: u32) -> Option<[u32; 4]> {
    let reach = Vec2::new(spread / aspect.max(1e-3), spread);
    let size_f = size.as_vec2();
    let low = ((uv - reach) * size_f).floor() - margin as f32;
    let high = ((uv + reach) * size_f).ceil() + margin as f32;
    let low = low.max(Vec2::ZERO).min(size_f);
    let high = high.max(Vec2::ZERO).min(size_f);
    let span = (high - low).as_uvec2();
    (span.x > 0 && span.y > 0).then_some([low.x as u32, low.y as u32, span.x, span.y])
}

fn init_pipelines(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    fullscreen_shader: Res<FullscreenShader>,
    asset_server: Res<AssetServer>,
    pipeline_cache: Res<PipelineCache>,
) {
    let shader: Handle<Shader> =
        asset_server.load("embedded://benilla_world/shaders/sun_shafts.wesl");
    let uniform = || uniform_buffer_sized(false, std::num::NonZero::new(UNIFORM_BYTES));
    let layout_march = BindGroupLayoutDescriptor::new(
        "sun_shafts_march_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (texture_depth_2d(), uniform()),
        ),
    );
    let layout_add = BindGroupLayoutDescriptor::new(
        "sun_shafts_add_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            (
                (0, texture_depth_2d()),
                (1, uniform()),
                (2, texture_2d(TextureSampleType::Float { filterable: true })),
                (3, sampler(SamplerBindingType::Filtering)),
            ),
        ),
    );
    let sampler = render_device.create_sampler(&SamplerDescriptor {
        min_filter: FilterMode::Linear,
        mag_filter: FilterMode::Linear,
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        ..Default::default()
    });
    let pipeline = |label: &'static str,
                    layout: &BindGroupLayoutDescriptor,
                    entry: &'static str,
                    format: TextureFormat,
                    blend: Option<BlendState>| RenderPipelineDescriptor {
        label: Some(label.into()),
        layout: vec![layout.clone()],
        vertex: fullscreen_shader.to_vertex_state(),
        fragment: Some(FragmentState {
            shader: shader.clone(),
            shader_defs: vec![],
            entry_point: Some(entry.into()),
            targets: vec![Some(ColorTargetState {
                format,
                blend,
                write_mask: ColorWrites::ALL,
            })],
            constants: Vec::new(),
        }),
        ..default()
    };
    let march = pipeline_cache.queue_render_pipeline(pipeline(
        "sun_shafts_march",
        &layout_march,
        "fs_march",
        RAYS_FORMAT,
        None,
    ));
    let soft = pipeline_cache.queue_render_pipeline(pipeline(
        "sun_shafts_soft",
        &layout_add,
        "fs_soft",
        RAYS_FORMAT,
        None,
    ));
    // Added to the frame; the frame's alpha stays its own.
    let add_blend = BlendState {
        color: BlendComponent {
            // The less, the brighter the frame is there already: a bright sky does not clip.
            src_factor: BlendFactor::OneMinusDst,
            dst_factor: BlendFactor::One,
            operation: BlendOperation::Add,
        },
        alpha: BlendComponent {
            src_factor: BlendFactor::Zero,
            dst_factor: BlendFactor::One,
            operation: BlendOperation::Add,
        },
    };
    let add = pipeline_cache.queue_render_pipeline(pipeline(
        "sun_shafts_add",
        &layout_add,
        "fs_add",
        TextureFormat::Rgba16Float,
        Some(add_blend),
    ));
    commands.insert_resource(ShaftPipelines {
        layout_march,
        layout_add,
        sampler,
        march,
        soft,
        add,
    });
}

/// Gives each world view its two quarter-size targets while there are beams to draw.
fn prepare_textures(
    mut commands: Commands,
    mut texture_cache: ResMut<TextureCache>,
    render_device: Res<RenderDevice>,
    frame: Option<Res<SunShaftsFrame>>,
    views: Query<(Entity, &ExtractedCamera, &FfxGlow, Option<&ShaftTextures>)>,
) {
    if frame.is_none_or(|f| f.strength <= 0.0) {
        return;
    }
    for (entity, camera, glow, existing) in &views {
        // The world view alone: a booth or a pane has no sky.
        if glow.state != FfxState::Player {
            continue;
        }
        let Some(size) = camera.physical_viewport_size else {
            continue;
        };
        let mut quarter = |label: &'static str| {
            texture_cache.get(
                &render_device,
                TextureDescriptor {
                    label: Some(label),
                    size: Extent3d {
                        width: (size.x / 4).max(8),
                        height: (size.y / 4).max(8),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format: RAYS_FORMAT,
                    usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                },
            )
        };
        let (rays, soft) = (quarter("sun_shafts_rays"), quarter("sun_shafts_soft"));
        if existing.is_some_and(|t| {
            t.rays.texture.id() == rays.texture.id() && t.soft.texture.id() == soft.texture.id()
        }) {
            continue;
        }
        let uniform = match existing {
            Some(t) => t.uniform.clone(),
            None => render_device.create_buffer(&BufferDescriptor {
                label: Some("sun_shafts_uniform"),
                size: UNIFORM_BYTES,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
        };
        commands.entity(entity).insert(ShaftTextures {
            rays,
            soft,
            uniform,
        });
    }
}

/// What the pass reads of a world view.
type ShaftView = (
    &'static ViewTarget,
    &'static ViewDepthStencilTexture,
    &'static ShaftTextures,
    &'static ExtractedView,
    &'static ExtractedCamera,
    &'static Msaa,
    Option<&'static crate::fsr::FsrState>,
);

/// `PostProcess`, before the glow: the march into the quarter-size target, its softening into
/// the second, then the add of that onto the frame the glow reads, the upscaled image where the
/// upscaler has written one. Each only where the beams' circle round the sun lies on the
/// picture. Not on a held frame of frame generation, which draws no world: the add would land a
/// second time.
fn sun_shafts_pass(
    view: ViewQuery<ShaftView>,
    frame: Option<Res<SunShaftsFrame>>,
    held: Option<Res<crate::fsr::FsrHeld>>,
    pipelines: Option<Res<ShaftPipelines>>,
    pipeline_cache: Res<PipelineCache>,
    queue: Res<RenderQueue>,
    mut render_context: RenderContext,
) {
    let (Some(frame), Some(pipelines)) = (frame, pipelines) else {
        return;
    };
    if frame.strength <= 0.0 || held.is_some_and(|h| h.0) {
        return;
    }
    let (target, depth, textures, view, camera, msaa, fsr) = view.into_inner();
    // The march reads single-sampled depth, and the add is built for the HDR main texture.
    if msaa.samples() > 1
        || target.main_texture_format() != TextureFormat::Rgba16Float
        || !depth
            .texture()
            .usage()
            .contains(TextureUsages::TEXTURE_BINDING)
    {
        return;
    }
    let (Some(march), Some(soft), Some(add)) = (
        pipeline_cache.get_render_pipeline(pipelines.march),
        pipeline_cache.get_render_pipeline(pipelines.soft),
        pipeline_cache.get_render_pipeline(pipelines.add),
    ) else {
        return; // still compiling: this frame has no beams
    };
    let world_from_view = view.world_from_view.to_matrix();
    let eye = view.world_from_view.translation();
    let clip_from_world = view.clip_from_view * world_from_view.inverse();
    let Some((uv, keep)) = on_screen(clip_from_world, eye, frame.to_sun) else {
        return;
    };
    let size = camera.physical_viewport_size.unwrap_or(UVec2::ONE);
    let aspect = size.x as f32 / size.y.max(1) as f32;
    let dials = Dials::session();
    let mut uniform = [0.0f32; 32];
    uniform[0..4].copy_from_slice(&[uv.x, uv.y, dials.full * frame.strength * keep, aspect]);
    uniform[4..7].copy_from_slice(&frame.colour);
    // A ray a little under the horizon still counts as sky: far land ends in haze there.
    uniform[8..12].copy_from_slice(&[eye.x, eye.y, eye.z, -0.02]);
    uniform[12..16].copy_from_slice(&[dials.reach, dials.decay, dials.spread, dials.sky]);
    uniform[16..32].copy_from_slice(&clip_from_world.inverse().to_cols_array());
    queue.write_buffer(&textures.uniform, 0, bytemuck::cast_slice(&uniform));

    let device = render_context.render_device().clone();
    let march_bind = device.create_bind_group(
        "sun_shafts_march",
        &pipeline_cache.get_bind_group_layout(&pipelines.layout_march),
        &BindGroupEntries::sequential((
            depth.attachment.depth_stencil_views().attachment_view(),
            textures.uniform.as_entire_binding(),
        )),
    );
    let reads = |label: &'static str, picture: &TextureView| {
        device.create_bind_group(
            label,
            &pipeline_cache.get_bind_group_layout(&pipelines.layout_add),
            &BindGroupEntries::with_indices((
                (0, depth.attachment.depth_stencil_views().attachment_view()),
                (1, textures.uniform.as_entire_binding()),
                (2, picture),
                (3, &pipelines.sampler),
            )),
        )
    };
    let soft_bind = reads("sun_shafts_soft", &textures.rays.default_view);
    let add_bind = reads("sun_shafts_add", &textures.soft.default_view);
    // The upscaled image, once the chain has written it, as the glow reads.
    let (onto, onto_size) = match fsr.and_then(|f| f.output().map(|v| (v, f.display_size()))) {
        Some(out) => out,
        None => {
            let s = target.main_texture().size();
            (target.main_texture_view(), UVec2::new(s.width, s.height))
        }
    };
    let quarter = {
        let s = textures.rays.texture.size();
        UVec2::new(s.width, s.height)
    };
    // The softening reads two texels round each of its own, the add one of the softened.
    let part = |size: UVec2, margin: u32| lit_part(uv, dials.spread, aspect, size, margin);
    let (Some(march_part), Some(soft_part), Some(add_part)) =
        (part(quarter, 4), part(quarter, 2), part(onto_size, 0))
    else {
        return;
    };
    let diagnostics = render_context.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    for (label, pipeline, bind, dst, load, [x, y, wide, high]) in [
        (
            "sun_shafts_march",
            march,
            &march_bind,
            &textures.rays.default_view,
            LoadOp::Clear(default()),
            march_part,
        ),
        (
            "sun_shafts_soft",
            soft,
            &soft_bind,
            &textures.soft.default_view,
            LoadOp::Clear(default()),
            soft_part,
        ),
        (
            "sun_shafts_add",
            add,
            &add_bind,
            onto,
            LoadOp::Load,
            add_part,
        ),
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
        pass.set_scissor_rect(x, y, wide, high);
        pass.draw(0..3, 0..1);
        span.end(&mut pass);
    }
}

pub(crate) struct SunShaftsPlugin;

impl Plugin for SunShaftsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SunShaftsFrame>()
            .add_plugins(ExtractResourcePlugin::<SunShaftsFrame>::default());
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .add_systems(RenderStartup, init_pipelines)
            .add_systems(
                Render,
                prepare_textures.in_set(RenderSystems::PrepareResources),
            )
            .add_systems(
                Core3d,
                sun_shafts_pass
                    .in_set(Core3dSystems::PostProcess)
                    .before(crate::ffx_glow::ffx_glow_pass),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(to_sun: Vec3, storm: f32) -> WowLighting {
        WowLighting {
            celestial_dir: to_sun,
            celestial_tint: [1.0, 0.8, 0.6],
            storm_bcc: storm,
            ..default()
        }
    }

    /// No beams at the setting's 0, by night or behind a storm; the most with the sun low.
    #[test]
    fn the_beams_follow_the_setting_the_suns_height_and_the_weather() {
        let low = Vec3::new(0.9, 0.2, 0.3).normalize();
        let high = Vec3::new(0.1, 1.0, 0.1).normalize();
        let under = Vec3::new(0.9, -0.2, 0.3).normalize();
        assert_eq!(SunShaftsFrame::of(&light(low, 0.0), 0.0), default());
        assert_eq!(SunShaftsFrame::of(&light(under, 0.0), 1.0), default());
        assert_eq!(SunShaftsFrame::of(&light(low, 0.8), 1.0), default());
        let (l, h) = (
            SunShaftsFrame::of(&light(low, 0.0), 1.0),
            SunShaftsFrame::of(&light(high, 0.0), 1.0),
        );
        assert!((l.strength - 1.0).abs() < 1e-5, "{l:?}");
        assert!((h.strength - 0.5).abs() < 1e-5, "{h:?}");
        assert_eq!(l.colour, [1.0, 0.8, 0.6]);
        // The setting scales it and ends at 2.
        assert!((SunShaftsFrame::of(&light(low, 0.0), 9.0).strength - 2.0).abs() < 1e-5);
    }

    /// The passes keep to the beams' circle: all of the picture with the sun in its middle, a
    /// part with the sun at its side, nothing once the circle has left it.
    #[test]
    fn the_passes_keep_to_the_circle_round_the_sun() {
        let size = UVec2::new(1600, 800);
        let part = |uv: [f32; 2], spread, margin| lit_part(uv.into(), spread, 2.0, size, margin);
        assert_eq!(part([0.5, 0.5], 1.0, 0), Some([0, 0, 1600, 800]));
        // The sun at the left edge: the circle ends half the width in.
        assert_eq!(part([0.0, 0.25], 1.0, 0), Some([0, 0, 800, 800]));
        assert_eq!(part([0.0, 0.25], 1.0, 4), Some([0, 0, 804, 800]));
        // A small circle well inside keeps its own box.
        assert_eq!(part([0.5, 0.5], 0.125, 0), Some([700, 300, 200, 200]));
        assert_eq!(part([0.5, 0.5], 0.125, 2), Some([698, 298, 204, 204]));
        assert_eq!(part([-0.75, 0.5], 1.0, 0), None);
        assert_eq!(part([0.5, 2.5], 1.0, 2), None);
    }

    /// The sun's place on the picture: the middle when the eye looks at it, nothing behind the
    /// eye, and less as it leaves the picture's edge.
    #[test]
    fn the_sun_is_found_on_the_picture() {
        let proj = bevy::math::proj::perspective_infinite_reverse(1.0, 1.6, 0.2);
        let eye = Vec3::new(10.0, 5.0, -3.0);
        let looking = |at: Vec3| {
            proj * Transform::from_translation(eye)
                .looking_to(at, Vec3::Y)
                .to_matrix()
                .inverse()
        };
        let sun = Vec3::new(0.6, 0.3, -0.7).normalize();
        let (uv, keep) = on_screen(looking(sun), eye, sun).unwrap();
        assert!((uv - Vec2::splat(0.5)).length() < 1e-3, "{uv}");
        assert_eq!(keep, 1.0);
        assert!(on_screen(looking(-sun), eye, sun).is_none());
        // Looking well beside it: off the picture, kept in part or not at all.
        let beside = (sun + Vec3::new(0.7, 0.0, 0.7)).normalize();
        if let Some((uv, keep)) = on_screen(looking(beside), eye, sun) {
            assert!(keep < 1.0 && !(0.0..=1.0).contains(&uv.x), "{uv} {keep}");
        }
    }
}
