// tortoise: a far view's terrain (`benilla_world::far_view`), one reduced map tile to a draw. Its
// ground is a picture of the tile's blended textures, lit by the authored normals and the baked
// shadow as `terrain.wgsl` lights them and fogged by the scene's own fog, so it continues the
// detailed terrain past the far-clip wall. No point lights, which end within `farclip`.
//
// Deviation (tortoise, the `horizonDistance` CVar): the reference draws the flat `.wdl` hull here
// (`wdl.wgsl`), because its horizon is an outline alone.

import bevy_pbr::render::{
    mesh_functions,
    forward_io::Vertex,
    view_transformations::position_world_to_clip,
    mesh_view_bindings::view,
};
import benilla_assets::shaders::air;
import benilla_assets::shaders::lamps;

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var ground: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var ground_samp: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var shading: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var grain: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var grain_samp: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var glow: texture_2d<f32>;

// The shared global light (`lighting::global_light`), mirrored up to the rows read here.
struct WowLight {
    light_ambient: vec4<f32>, // 0
    light_diffuse: vec4<f32>, // 1
    light_sun: vec4<f32>,     // 2 xyz = the sun's travel direction
    light_spec: vec4<f32>,    // 3 rgb = the sheen's colour; w = its shininess
    fog_color: vec4<f32>,     // 4 w = enable (>0.5 ⇒ blend)
    fog_params: vec4<f32>,    // 5 x = start yd; y = end yd; z = horizon yd; w = farclip wall
    _rows: array<vec4<f32>, 13>, // 6-18, of which 12 .w = the lamps' clock
    cliff: vec4<f32>,         // 19 z = the `cliffDetail` switch
    _point_count: vec4<f32>,  // 20
    _points: array<vec4<f32>, 512>,
    mist: air::Air,
};
@group(constants::MATERIAL_BIND_GROUP) @binding(90) var<storage, read> w: WowLight;

// The handover at the wall, `wdl.wgsl`'s: the tiles start 33 yd inside it, which closes the seam,
// and stay behind the detailed world there. Past the wall they keep their own depth.
const FAR_OVERLAP: f32 = 33.0;
const FAR_DEPTH_PUSH: f32 = 0.999;

// Rock grain on steep ground, laid on from the side at two repeat lengths, the longer one turned so
// that they never line up into a visible repeat. The slope limits are `terrain.wgsl`'s.
const CLIFF_START: f32 = 0.30;
const CLIFF_FULL: f32 = 0.55;
const GRAIN_FINE: f32 = 110.0; // yards a repeat
const GRAIN_COARSE: f32 = 390.0;
const GRAIN_TURN: vec2<f32> = vec2<f32>(0.90, 0.435); // cosine and sine
const GRAIN_STRENGTH: f32 = 0.45; // from the darkest to the brightest grain
/// The terrain textures' repeats along a tile: eight to a chunk, sixteen chunks.
const GROUND_REPEATS: f32 = 128.0;

struct FarVsOut {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) uv: vec2<f32>,
    // How thick the mist's banks are before this corner (`air::banked`).
    @location(2) bank: vec4<f32>,
    // 1 while no detailed tile stands here (`far_view::stream`): the wall is a plane before the
    // eye and the detailed world a square round it, so toward the picture's sides a tile can lie
    // before the wall and past that square.
    @location(3) @interpolate(flat) bare: u32,
}

struct FarFsOut {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
}

@vertex
fn vertex(in: Vertex) -> FarVsOut {
    var out: FarVsOut;
    let world_from_local = mesh_functions::get_world_from_local(in.instance_index);
    out.world_position =
        mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(in.position, 1.0));
    out.clip_position = position_world_to_clip(out.world_position.xyz);
    out.uv = in.uv;
    out.bare = mesh_functions::get_tag(in.instance_index);
    out.bank = air::banked(
        w.mist, view.world_position.xyz, out.world_position.xyz - view.world_position.xyz);
    return out;
}

/// The grain at two scales off one side plane, a half where it is neutral.
fn grain_from(uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> f32 {
    let fine = 1.0 / GRAIN_FINE;
    let c = GRAIN_TURN / GRAIN_COARSE;
    let coarse = mat2x2<f32>(c.x, -c.y, c.y, c.x);
    return 0.5 * textureSampleGrad(grain, grain_samp, uv * fine, dx * fine, dy * fine).r
        + 0.5 * textureSampleGrad(grain, grain_samp, coarse * uv, coarse * dx, coarse * dy).r;
}

/// A texture gradient `d` no shorter than `least`.
fn no_finer(d: vec2<f32>, least: f32) -> vec2<f32> {
    return d * max(1.0, least / max(length(d), 1e-6));
}

fn shade(in: FarVsOut) -> FarFsOut {
    let eye_z = -(view.view_from_world * vec4<f32>(in.world_position.xyz, 1.0)).z;
    let wall = w.fog_params.w;
    if (wall > 0.0 && in.bare == 0u && eye_z < wall - FAR_OVERLAP) {
        discard;
    }

    let side = in.world_position.xyz;
    let side_dx = dpdx(side);
    let side_dy = dpdy(side);
    let s = textureSampleBias(shading, ground_samp, in.uv, view.mip_bias);
    let n = s.rgb * 2.0 - 1.0;
    let up = normalize(n);
    let steep = select(0.0, smoothstep(CLIFF_START, CLIFF_FULL, 1.0 - up.y), w.cliff.z > 0.5);

    // The picture still holds the ground textures' repeat, which a cliff stretches into vertical
    // lines a few pixels apart: there it is read a whole repeat at a time.
    let lod = exp2(view.mip_bias);
    let least = steep / GROUND_REPEATS;
    let uv_dx = no_finer(dpdx(in.uv) * lod, least);
    let uv_dy = no_finer(dpdy(in.uv) * lod, least);
    let picture = textureSampleGrad(ground, ground_samp, in.uv, uv_dx, uv_dy);
    var color = picture.rgb;
    let bright = textureSampleGrad(glow, ground_samp, in.uv, uv_dx, uv_dy).rgb;

    // `terrain.wgsl`'s primary without its point lights, and its shadow factor; no light falls on
    // `bright`. The normal is a mean over the pixel's ground and keeps its length.
    let l = -normalize(w.light_sun.xyz);
    let primary = clamp(
        w.light_ambient.rgb + w.light_diffuse.rgb * max(dot(n, l), 0.0),
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );
    if (steep > 0.0) {
        // An east or west wall is seen in the plane of south and up, the others in east and up.
        let facing = pow(abs(up.xz), vec2<f32>(4.0));
        let east = facing.x / max(facing.x + facing.y, 1e-6);
        let g = east * grain_from(side.zy, side_dx.zy, side_dy.zy)
            + (1.0 - east) * grain_from(side.xy, side_dx.xy, side_dy.xy);
        color *= 1.0 + GRAIN_STRENGTH * steep * (g - 0.5);
    }
    let diffuse_term = (color * primary + bright) * (0.3 * s.a + 0.7);
    // Its sun sheen, whose mask is the picture's alpha.
    let h = normalize(l + normalize(view.world_position.xyz - in.world_position.xyz));
    let sheen = w.light_spec.rgb * pow(max(dot(up, h), 0.0), w.light_spec.w);
    let spec_term = clamp(sheen, vec3<f32>(0.0), vec3<f32>(1.0)) * picture.a * s.a;
    let gleam = lamps::gleam(w._rows[6].w, w.light_diffuse.rgb);
    var rgb = clamp(diffuse_term + spec_term * gleam, vec3<f32>(0.0), vec3<f32>(1.0));

    if (w.fog_color.w > 0.5) {
        if (w.mist.state.x > 0.5) {
            rgb = air::seen(
                w.mist,
                w.fog_color.xyz,
                view.world_position.xyz,
                in.world_position.xyz,
                eye_z,
                rgb,
                in.bank,
            );
        } else {
            let along = air::along(in.world_position.xyz - view.world_position.xyz, eye_z);
            rgb = mix(w.fog_color.xyz, rgb, air::far_visibility(w.fog_params, eye_z, along));
        }
    }

    var out: FarFsOut;
    // Raw gamma out; the frame decodes once, in the FFXGlow combine.
    out.color = vec4<f32>(rgb, 1.0);
    var depth = in.clip_position.z;
    if (wall > 0.0 && in.bare == 0u) {
        let eye = view.world_position.xyz;
        let near = view.clip_from_view[3][2];
        depth = min(
            depth, air::at_the_wall(w.mist, eye, depth, eye_z, near, wall, FAR_DEPTH_PUSH));
    }
    out.depth = depth;
    return out;
}

// The promise that the written depth is never nearer than the surface's own, so the chip may test
// before it shades (`promise_depth`). It stands on the entry point, which a condition can only
// switch as a whole: two entry points over one body.
@if(DEPTH_PROMISE)
@fragment
@early_depth_test(less_equal)
fn fragment(in: FarVsOut) -> FarFsOut {
    return shade(in);
}
@else
@fragment
fn fragment(in: FarVsOut) -> FarFsOut {
    return shade(in);
}
