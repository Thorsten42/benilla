//! tortoise: lamp halos. The air round a lamp catches its light: each lamp of the player's own
//! table ([`crate::lighting::LampTable`]) wears a glow of its colour, wider and brighter the
//! thicker the mist, while the `lampLight` CVar is above 0; so do campfires and other lights of
//! models, and lava. One quad a lamp, turned to the eye and added onto the world view's frame
//! before the glow (`shaders/lamp_halos.wesl`), as bright as all the air
//! before what the frame shows there sends of the lamp's light; and as the mist's small clouds
//! drift past a lamp its glow swells and sinks with them. The same pass draws the sparks that rise
//! from lava near the eye ([`crate::liquid::lava::embers`]), a small bright point a spark. At 0, the default, or without a table nothing is drawn and the frame is the
//! reference's.
//!
//! The glows are faint by day and in clear air, and at their most at night in mist. The pass
//! reads a single-sampled depth: with `gxMultisample` above 1 there are none.
//!
//! Deviation (tortoise, the `lampLight` CVar): the reference draws a lamp's glow as part of its
//! model alone, because it has no pass that reads the frame's depth and no mist for a light to
//! fall into.

use bevy::core_pipeline::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_resource::binding_types::{texture_depth_2d, uniform_buffer_sized};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::{ExtractedView, Msaa, ViewDepthStencilTexture, ViewTarget};
use bevy::render::{RenderApp, RenderStartup};

use benilla_farview::air::{self, Air, BROAD, LOW};
use benilla_farview::drift::{self, CLOUD_ROWS};

use crate::ffx_glow::{FfxGlow, FfxState};
use crate::lighting::{LampRows, WowLighting};

/// The halos one frame draws; `lamp_halos.wesl`'s `MAX_HALOS`.
pub(crate) const MAX_HALOS: usize = 128;
/// The yards from the eye at which a lamp's halo is gone; it fades over the last three tenths.
pub(crate) const REACH: f32 = 280.0;

/// The places sparks rise from that one frame draws, and the sparks of each; `lamp_halos.wesl`'s
/// `MAX_EMBERS` and `SPARKS`.
const MAX_EMBERS: usize = 64;
const SPARKS: usize = 4;
/// The yards from the eye at which a spark is gone.
const EMBER_REACH: f32 = 70.0;

/// The uniform's `f32`s: a `mat4x4` and six `vec4`, two `vec4` a lamp, then one a place of sparks.
const HEAD: usize = 40;
const EMBERS_AT: usize = HEAD + MAX_HALOS * 8;
const UNIFORM_FLOATS: usize = EMBERS_AT + MAX_EMBERS * 4;
const UNIFORM_BYTES: u64 = (UNIFORM_FLOATS * 4) as u64;

/// What a ball's middle adds of its lamp's colour at night in thick mist, at the setting's 1.
const FULL: f32 = 0.95;
/// The share of that in clear air, and by day.
const CLEAR: f32 = 0.45;
const DAY: f32 = 0.15;
/// The yards of mist that count as thick: the two near layers' depth over them.
const MIST_YARDS: f32 = 60.0;
/// How far a glow reaches against its ball's radius, in clear air and in thick mist.
const WIDE: [f32; 2] = [1.5, 4.8];
/// The share of the ball's radius that the bright core takes.
const CORE: f32 = 0.3;
/// The share of the mist's own depth that dims a glow on its way to the eye: less than all of it,
/// as the light the mist takes it also hands on.
const DIMS: f32 = 0.35;
/// And how much of what the fog leaves of the lamp itself its glow keeps, as a power: a lamp's
/// light is seen a little farther than the lamp, and not through a haze that hides the mountain
/// it hangs on.
const FOGGED: f32 = 0.8;
/// How much a small cloud of the mist that hangs round a lamp swells its glow, and the least and
/// most that is left of it.
const SWELL: f32 = 0.9;
const SWELLS: [f32; 2] = [0.4, 1.9];
/// The models' lights and the lava beside the table's lamps that a frame takes at most.
const MAX_OTHERS: usize = 48;

/// The look's dials. The defaults are the look; a session can move them to try another
/// (`$WOW_LAMP_HALO`, 0 to 2, the strength, 0 is off; `$WOW_LAMP_HALO_SIZE`, 0.25 to 4;
/// `$WOW_LAVA_SPARKS`, 0 to 2, how bright lava's sparks are).
#[derive(Clone, Copy)]
struct Dials {
    strength: f32,
    size: f32,
    sparks: f32,
}

impl Dials {
    fn session() -> Self {
        static DIALS: std::sync::OnceLock<Dials> = std::sync::OnceLock::new();
        *DIALS.get_or_init(|| {
            let dial = |name: &str, low: f32, high: f32| {
                std::env::var(name)
                    .ok()
                    .and_then(|v| v.parse::<f32>().ok())
                    .filter(|v| v.is_finite())
                    .map_or(1.0, |v| v.clamp(low, high))
            };
            Dials {
                strength: dial("WOW_LAMP_HALO", 0.0, 2.0),
                size: dial("WOW_LAMP_HALO_SIZE", 0.25, 4.0),
                sparks: dial("WOW_LAVA_SPARKS", 0.0, 2.0),
            }
        })
    }
}

fn smooth(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The depth a yard of the mist's two near layers has round the eye; 0 without mist.
pub(crate) fn mist_per_yard(air: Option<&Air>) -> f32 {
    air.map_or(0.0, |air| {
        (air.layers.of[BROAD].density + air.layers.of[LOW].density) * air.density
    })
}

/// How thick the mist is round the eye, 0 to 1: what [`MIST_YARDS`] of it hide.
fn thickness(per_yard: f32) -> f32 {
    1.0 - (-per_yard.max(0.0) * MIST_YARDS).exp()
}

/// What the pass needs of the frame beside the lamps; at 0 it stands down.
#[derive(Resource, Clone, Default, PartialEq, Debug, ExtractResource)]
#[extract_app(bevy::render::RenderApp)]
pub(crate) struct LampHalosFrame {
    /// The setting times what the hour and the air leave, and how much larger the mist makes a
    /// ball.
    strength: f32,
    size: f32,
    /// The moment a fire's waver is read at ([`crate::lighting::LampWork::clock`]).
    clock: f32,
    /// How much of a glow a yard of the air takes on its way to the eye.
    dims: f32,
    /// The game's own fog: the yards it starts and ends at.
    fog: (f32, f32),
    /// The mist's rows round the eye ([`Air::rows`]), if there is any.
    air: Option<Box<[[f32; 4]; air::ROWS]>>,
    /// The lights beside the table's lamps, as [`crate::lighting::LampRows::halos`]'s.
    others: Vec<[f32; 8]>,
    /// Where lava's sparks rise from, and how bright they are.
    embers: Vec<[f32; 4]>,
    sparks: f32,
}

impl LampHalosFrame {
    /// The frame's halos from the setting (`lampLight`, 0 to 2), the light, the mist's depth a
    /// yard ([`mist_per_yard`]) and the moment a fire's waver is read at.
    pub(crate) fn of(setting: f32, light: &WowLighting, mist_per_yard: f32, clock: f32) -> Self {
        let dials = Dials::session();
        if setting <= 0.0 || dials.strength <= 0.0 {
            return Self::default();
        }
        // Full with the visible sun under the horizon, the day's share with it up.
        let night = 1.0 - smooth(-0.05, 0.2, light.celestial_dir.normalize_or_zero().y);
        let hour = DAY + (1.0 - DAY) * night;
        let mist = thickness(mist_per_yard);
        Self {
            strength: setting.min(2.0)
                * dials.strength
                * FULL
                * hour
                * (CLEAR + (1.0 - CLEAR) * mist),
            size: dials.size * (WIDE[0] + (WIDE[1] - WIDE[0]) * mist),
            clock,
            dims: DIMS * mist_per_yard.max(0.0),
            fog: (light.fog_start, light.fog_end),
            air: None,
            others: Vec::new(),
            embers: Vec::new(),
            sparks: 0.0,
        }
    }

    /// The sparks of the lava round `eye` with it.
    pub(crate) fn sparks<'a>(
        mut self,
        lava: impl Iterator<Item = &'a crate::liquid::lava::Patch>,
        eye: Vec3,
    ) -> Self {
        let dial = Dials::session().sparks;
        if self.strength > 0.0 && dial > 0.0 && self.clock > 0.0 {
            self.embers = crate::liquid::lava::embers(lava, eye, EMBER_REACH, MAX_EMBERS);
            self.sparks = dial;
        }
        self
    }

    /// The mist's small clouds with it, and the lights beside the lamps' table: models' own
    /// (campfires, a torch in a hand, a spell in flight) and lava, `eye` the nearest first. One
    /// that hangs where the table has a lamp is that lamp.
    pub(crate) fn with(
        mut self,
        air: Option<&Air>,
        eye: Vec3,
        known: &[[f32; 8]],
        others: impl Iterator<Item = Other>,
    ) -> Self {
        if self.strength <= 0.0 {
            return self;
        }
        self.air = air.map(|air| Box::new(air.rows(eye.to_array())));
        let mut near: Vec<(f32, Other)> = others
            .map(|o| (o.at.distance_squared(eye), o))
            .filter(|(d2, _)| *d2 < REACH * REACH)
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, o) in near {
            if self.others.len() >= MAX_OTHERS {
                break;
            }
            let same = |h: &[f32; 8]| Vec3::new(h[0], h[1], h[2]).distance(o.at) < SAME;
            if known.iter().chain(&self.others).any(same) {
                continue;
            }
            self.others.push(o.row());
        }
        self
    }

    /// How much more or less of its glow a lamp at `way` from the eye shows for the small cloud
    /// that hangs round it.
    fn swell(&self, way: Vec3) -> f32 {
        self.air.as_ref().map_or(1.0, |rows| {
            let clouds: [_; CLOUD_ROWS] = std::array::from_fn(|i| rows[air::CLOUDS_AT + i]);
            let thick = drift::cloud_at(&clouds, way.to_array(), 0..drift::CLOUDS_NEAR);
            (1.0 + SWELL * thick).clamp(SWELLS[0], SWELLS[1])
        })
    }

    /// How much of its glow the fog leaves a lamp at `way` from the eye.
    fn clear(&self, way: Vec3) -> f32 {
        let (start, end) = self.fog;
        let ramp = ((end - way.length()) / (end - start).max(0.001)).clamp(0.0, 1.0);
        let mist = self
            .air
            .as_ref()
            .map_or(1.0, |rows| air::left(rows, way.to_array()));
        (ramp * mist).powf(FOGGED)
    }
}

/// Two lights nearer each other than this are one, yards.
const SAME: f32 = 3.0;

/// A light that is no lamp of the table.
pub(crate) struct Other {
    pub(crate) at: Vec3,
    /// Its colour, 0 to 1 and what is more.
    pub(crate) colour: [f32; 3],
    /// Its ball's radius in yards.
    pub(crate) radius: f32,
    /// Lava: it swells slowly, no flame's flicker.
    pub(crate) slow: bool,
}

impl Other {
    fn row(&self) -> [f32; 8] {
        let [r, g, b] = self.colour.map(|c| c.clamp(0.0, 1.5));
        let Vec3 { x, y, z } = self.at;
        [
            x,
            y,
            z,
            self.radius,
            r,
            g,
            b,
            f32::from(u8::from(self.slow)),
        ]
    }
}

/// A lamp's ball: its radius from the reach of its light.
pub(crate) fn radius(end: f32) -> f32 {
    (end * 0.3).clamp(2.0, 8.0)
}

/// The layout, the pipeline and the one uniform, built at startup so nothing compiles in play.
#[derive(Resource)]
struct HaloPipeline {
    layout: BindGroupLayoutDescriptor,
    pipeline: CachedRenderPipelineId,
    uniform: Buffer,
}

fn init_pipeline(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    asset_server: Res<AssetServer>,
    pipeline_cache: Res<PipelineCache>,
) {
    let shader: Handle<Shader> =
        asset_server.load("embedded://benilla_world/shaders/lamp_halos.wesl");
    let layout = BindGroupLayoutDescriptor::new(
        "lamp_halos_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::VERTEX_FRAGMENT,
            (
                texture_depth_2d(),
                uniform_buffer_sized(false, std::num::NonZero::new(UNIFORM_BYTES)),
            ),
        ),
    );
    // Added to the frame; the frame's alpha stays its own.
    let blend = BlendState {
        color: BlendComponent {
            src_factor: BlendFactor::One,
            dst_factor: BlendFactor::One,
            operation: BlendOperation::Add,
        },
        alpha: BlendComponent {
            src_factor: BlendFactor::Zero,
            dst_factor: BlendFactor::One,
            operation: BlendOperation::Add,
        },
    };
    let pipeline = pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some("lamp_halos".into()),
        layout: vec![layout.clone()],
        vertex: VertexState {
            constants: Default::default(),
            shader: shader.clone(),
            shader_defs: vec![],
            entry_point: Some("vs_halo".into()),
            buffers: vec![],
        },
        fragment: Some(FragmentState {
            shader,
            shader_defs: vec![],
            entry_point: Some("fs_halo".into()),
            targets: vec![Some(ColorTargetState {
                format: TextureFormat::Rgba16Float,
                blend: Some(blend),
                write_mask: ColorWrites::ALL,
            })],
            constants: Vec::new(),
        }),
        ..default()
    });
    let uniform = render_device.create_buffer(&BufferDescriptor {
        label: Some("lamp_halos_uniform"),
        size: UNIFORM_BYTES,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    commands.insert_resource(HaloPipeline {
        layout,
        pipeline,
        uniform,
    });
}

/// What the pass reads of a world view.
type HaloView = (
    &'static ViewTarget,
    &'static ViewDepthStencilTexture,
    &'static ExtractedView,
    &'static FfxGlow,
    &'static Msaa,
);

/// The uniform's header for a view: its matrices and axes, the frame's strength and size, and
/// what the sparks need: the moment, their brightness and the lamps drawn before them.
fn header(
    world_from_view: &GlobalTransform,
    clip_from_view: Mat4,
    frame: &LampHalosFrame,
    target: UVec2,
    lamps: usize,
) -> [f32; HEAD] {
    let clip_from_world = clip_from_view * world_from_view.to_matrix().inverse();
    let eye = world_from_view.translation();
    let turn = world_from_view.rotation();
    let (right, up, toward) = (turn * Vec3::X, turn * Vec3::Y, turn * Vec3::NEG_Z);
    // An infinite reversed projection writes the near plane's distance here.
    let near = clip_from_view.w_axis.z;
    let mut out = [0.0f32; HEAD];
    out[0..16].copy_from_slice(&clip_from_world.to_cols_array());
    out[16..20].copy_from_slice(&[eye.x, eye.y, eye.z, near]);
    out[20..24].copy_from_slice(&[right.x, right.y, right.z, frame.strength]);
    out[24..28].copy_from_slice(&[up.x, up.y, up.z, REACH]);
    out[28..32].copy_from_slice(&[toward.x, toward.y, toward.z, frame.dims]);
    let half = [clip_from_view.x_axis.x, clip_from_view.y_axis.y].map(|v| 1.0 / v);
    out[32..36].copy_from_slice(&[target.x as f32, target.y as f32, half[0], half[1]]);
    out[36..40].copy_from_slice(&[frame.clock, frame.sparks, lamps as f32, EMBER_REACH]);
    out
}

/// `PostProcess`, before the glow: the halos onto the frame the glow reads.
#[allow(clippy::too_many_arguments)]
fn lamp_halos_pass(
    view: ViewQuery<HaloView>,
    frame: Option<Res<LampHalosFrame>>,
    lamps: Option<Res<LampRows>>,
    pipeline: Option<Res<HaloPipeline>>,
    pipeline_cache: Res<PipelineCache>,
    queue: Res<RenderQueue>,
    mut render_context: RenderContext,
) {
    let (Some(frame), Some(lamps), Some(pipeline)) = (frame, lamps, pipeline) else {
        return;
    };
    let halos = lamps.halos();
    if frame.strength <= 0.0
        || (halos.is_empty() && frame.others.is_empty() && frame.embers.is_empty())
    {
        return;
    }
    let (target, depth, view, glow, msaa) = view.into_inner();
    // The world view alone, a single-sampled depth it can read, and the HDR frame.
    if glow.state != FfxState::Player
        || msaa.samples() > 1
        || target.main_texture_format() != TextureFormat::Rgba16Float
        || !depth
            .texture()
            .usage()
            .contains(TextureUsages::TEXTURE_BINDING)
    {
        return;
    }
    let Some(draw) = pipeline_cache.get_render_pipeline(pipeline.pipeline) else {
        return; // still compiling: this frame has no halos
    };
    let s = target.main_texture().size();
    let (onto, size) = (target.main_texture_view(), UVec2::new(s.width, s.height));
    let mut uniform = [0.0f32; UNIFORM_FLOATS];
    // The lights beside the table's first: they are few, and near.
    let count = (halos.len() + frame.others.len()).min(MAX_HALOS);
    uniform[..HEAD].copy_from_slice(&header(
        &view.world_from_view,
        view.clip_from_view,
        &frame,
        size,
        count,
    ));
    let eye = view.world_from_view.translation();
    for (i, halo) in frame.others.iter().chain(halos).take(count).enumerate() {
        let at = HEAD + i * 8;
        uniform[at..at + 8].copy_from_slice(halo);
        uniform[at + 7] = uniform[at + 3] * CORE;
        uniform[at + 3] *= frame.size;
        // A fire's ball beats with its light on the ground.
        let flicker = crate::lighting::LampWork::flicker();
        let beat = if halo[7] > 0.0 {
            crate::lighting::heave(halo[0], halo[2], flicker, frame.clock)
        } else {
            let colour = [halo[4], halo[5], halo[6]];
            crate::lighting::waver(halo[0], halo[2], colour, flicker, frame.clock)
        };
        let way = Vec3::new(halo[0], halo[1], halo[2]) - eye;
        let shown = beat * frame.swell(way) * frame.clear(way);
        for c in &mut uniform[at + 4..at + 7] {
            *c *= shown;
        }
    }
    for (i, ember) in frame.embers.iter().take(MAX_EMBERS).enumerate() {
        uniform[EMBERS_AT + i * 4..][..4].copy_from_slice(ember);
    }
    let sparks = frame.embers.len().min(MAX_EMBERS) * SPARKS;
    queue.write_buffer(&pipeline.uniform, 0, bytemuck::cast_slice(&uniform));

    let bind = render_context.render_device().create_bind_group(
        "lamp_halos",
        &pipeline_cache.get_bind_group_layout(&pipeline.layout),
        &BindGroupEntries::sequential((
            depth.attachment.depth_stencil_views().attachment_view(),
            pipeline.uniform.as_entire_binding(),
        )),
    );
    let diagnostics = render_context.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let mut pass = render_context
        .command_encoder()
        .begin_render_pass(&RenderPassDescriptor {
            label: Some("lamp_halos"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: onto,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Load,
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    let span = diagnostics.pass_span(&mut pass, "lamp_halos");
    pass.set_pipeline(draw);
    pass.set_bind_group(0, &bind, &[]);
    pass.draw(0..6, 0..(count + sparks) as u32);
    span.end(&mut pass);
}

pub(crate) struct LampHalosPlugin;

impl Plugin for LampHalosPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LampHalosFrame>()
            .add_plugins(ExtractResourcePlugin::<LampHalosFrame>::default());
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .add_systems(RenderStartup, init_pipeline)
            .add_systems(
                Core3d,
                lamp_halos_pass
                    .in_set(Core3dSystems::PostProcess)
                    // A cloud bank hides the lamps behind it with the land.
                    .before(crate::cloud_banks::CloudBanksPass)
                    .before(crate::ffx_glow::ffx_glow_pass),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(sun_height: f32) -> WowLighting {
        WowLighting {
            celestial_dir: Vec3::new(0.7, sun_height, 0.7).normalize(),
            ..default()
        }
    }

    /// No halos at the setting's 0; faint by day and in clear air; the most at night in mist,
    /// where the balls are larger too.
    #[test]
    fn the_halos_follow_the_setting_the_hour_and_the_mist() {
        let (night, day) = (light(-0.3), light(0.8));
        assert_eq!(LampHalosFrame::of(0.0, &night, 0.0, 0.0), default());
        let clear = LampHalosFrame::of(1.0, &night, 0.0, 0.0);
        let thick = LampHalosFrame::of(1.0, &night, 0.05, 0.0);
        let by_day = LampHalosFrame::of(1.0, &day, 0.05, 0.0);
        assert!((clear.strength - FULL * CLEAR).abs() < 1e-5, "{clear:?}");
        assert!(
            thick.strength > 0.9 * FULL && thick.strength <= FULL,
            "{thick:?}"
        );
        assert!(
            (by_day.strength - thick.strength * DAY).abs() < 1e-5,
            "{by_day:?}"
        );
        assert!(thick.size > clear.size);
        // The setting scales it and ends at 2.
        let most = LampHalosFrame::of(9.0, &night, 0.0, 0.0);
        assert!((most.strength - 2.0 * clear.strength).abs() < 1e-5);
    }

    /// A ball is a part of its lamp's reach, within two and eight yards.
    #[test]
    fn a_ball_is_sized_by_its_lamps_reach() {
        assert_eq!(radius(1.0), 2.0);
        assert!((radius(15.0) - 4.5).abs() < 1e-5);
        assert_eq!(radius(90.0), 8.0);
    }

    /// The header carries the eye, the axes and the near plane where the shader reads them.
    #[test]
    fn the_header_carries_the_view() {
        let eye = Vec3::new(10.0, 5.0, -3.0);
        let world_from_view =
            GlobalTransform::from(Transform::from_translation(eye).looking_to(Vec3::X, Vec3::Y));
        let proj = bevy::math::proj::perspective_infinite_reverse(1.0, 1.6, 0.2);
        let frame = LampHalosFrame {
            strength: 0.4,
            size: 1.0,
            ..default()
        };
        let h = header(&world_from_view, proj, &frame, UVec2::new(1920, 1200), 7);
        assert_eq!(&h[16..19], &eye.to_array());
        assert!((h[19] - 0.2).abs() < 1e-6, "the near plane: {}", h[19]);
        assert_eq!(h[23], 0.4);
        assert_eq!(h[27], REACH);
        // Looking along +X: toward is +X, up is +Y, right is +Z.
        assert!((Vec3::from_slice(&h[28..31]) - Vec3::X).length() < 1e-5);
        assert!((Vec3::from_slice(&h[24..27]) - Vec3::Y).length() < 1e-5);
        assert!((Vec3::from_slice(&h[20..23]) - Vec3::Z).length() < 1e-5);
        assert_eq!(&h[32..34], &[1920.0, 1200.0]);
        assert_eq!(h[38], 7.0, "the sparks follow the lamps");
        assert!((h[34] / h[35] - 1.6).abs() < 1e-5, "the picture's shape");
        // A point before the eye lands in the picture's middle.
        let clip = Mat4::from_cols_slice(&h[0..16]) * (eye + Vec3::X * 30.0).extend(1.0);
        assert!((clip.truncate() / clip.w).truncate().length() < 1e-4);
    }

    /// A campfire wears a glow of its own, once: not again where the table has a lamp, and none
    /// past the reach; the nearest come first.
    #[test]
    fn a_models_own_light_glows_where_the_table_has_no_lamp() {
        let other = |x: f32| Other {
            at: Vec3::X * x,
            colour: [1.0, 0.5, 0.2],
            radius: 4.0,
            slow: false,
        };
        let known = [[50.0, 0.0, 0.0, 4.0, 1.0, 1.0, 1.0, 0.0]];
        let lights = || [90.0, 51.0, 20.0, 21.0, 900.0].into_iter().map(other);
        let frame = LampHalosFrame::of(1.0, &light(-0.3), 0.0, 0.0);
        let with = frame.with(None, Vec3::ZERO, &known, lights());
        let at: Vec<f32> = with.others.iter().map(|h| h[0]).collect();
        assert_eq!(at, [20.0, 90.0]);
        assert_eq!(with.swell(Vec3::X), 1.0, "no mist, no clouds in it");
        let off = LampHalosFrame::default().with(None, Vec3::ZERO, &known, lights());
        assert!(off.others.is_empty());
    }
}
