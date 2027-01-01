// tortoise: a far view's water (`benilla_world::far_view`), a tile's liquid as a few quads.
// It continues `liquid.wgsl`'s ADT arm past the far-clip wall: the same combine over the same depth
// swatch, colour and opacity, with the animated sheet at its mean, which is what its mips show from
// here. It starts exactly at the wall, because two blended waters over each other would darken.
//
// Deviation (tortoise, the `horizonDistance` CVar): the reference draws no water past `farclip`,
// because its horizon is an outline alone.

import bevy_pbr::render::{
    mesh_functions,
    forward_io::Vertex,
    view_transformations::position_world_to_clip,
    mesh_view_bindings::{view, globals},
};
import benilla_assets::shaders::air;
import benilla_assets::shaders::water;

// The shared global light (`lighting::global_light`), mirrored up to the rows read here.
struct WowLight {
    light_ambient: vec4<f32>, // 0
    light_diffuse: vec4<f32>, // 1
    light_sun: vec4<f32>,     // 2 xyz = the sun's travel direction
    light_spec: vec4<f32>,    // 3 rgb = the sheen's colour
    fog_color: vec4<f32>,     // 4 w = enable (>0.5 ⇒ blend)
    fog_params: vec4<f32>,    // 5 x = start yd; y = end yd; z = horizon yd; w = farclip wall
    _sh: array<vec4<f32>, 7>, // 6-12
    water_river: array<vec4<f32>, 2>, // 13-14 shallow, deep
    water_ocean: array<vec4<f32>, 2>, // 15-16 shallow, deep
    grade: vec4<f32>,         // 17 x = how far it is night
    _wmo_fog_color: vec4<f32>, // 18
    wmo_fog_params: vec4<f32>, // 19 w = `waterDetail`
    sky_high: vec4<f32>,      // 20 yzw = the sky under its zenith
    _points: array<vec4<f32>, 512>,
    mist: air::Air,
};
@group(constants::MATERIAL_BIND_GROUP) @binding(90) var<storage, read> w: WowLight;
// The world as an eye under the water sees it, as `liquid.wesl` has it.
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var mirror: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(106) var mirror_samp: sampler;

// As in `far_tile.wgsl`.
const FAR_DEPTH_PUSH: f32 = 0.999;

/// Water's own shininess (`lighting::WATER_SHININESS`).
const SHININESS: f32 = 6.0;

struct FarVsOut {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    // 0 river and lake, 1 ocean, 2 magma and slime, 3 the open sea, which has no detailed water
    // inside the wall.
    @location(1) @interpolate(flat) kind: f32,
    // The mean texel of the liquid's animated sheet.
    @location(2) @interpolate(flat) sheet: vec4<f32>,
    // The depth coordinate, 0 at the shore to 1.
    @location(3) depth: f32,
    // How thick the mist's banks are before this corner (`air::banked`).
    @location(4) bank: vec4<f32>,
    // 1 while no detailed tile stands here, as in `far_tile.wesl`.
    @location(5) @interpolate(flat) bare: u32,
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
    out.kind = in.uv.x;
    out.bare = mesh_functions::get_tag(in.instance_index);
    out.depth = in.uv.y;
@if(VERTEX_COLORS)
    out.sheet = in.color;
    out.bank = air::banked(
        w.mist, view.world_position.xyz, out.world_position.xyz - view.world_position.xyz);
    return out;
}

// `liquid.wgsl`'s depth swatch.
fn swatch_row(shallow: vec4<f32>, deep: vec4<f32>, i: f32, ocean: bool) -> vec4<f32> {
    let c0 = vec4<f32>(round(shallow.rgb * 255.0), floor(shallow.w * 255.0));
    let c1 = vec4<f32>(round(deep.rgb * 255.0), floor(deep.w * 255.0));
    let row = c0 + floor(i * (c1 - c0) / 64.0);
    if ocean && i >= 63.0 {
        return vec4<f32>(floor(row.rgb * 0.9), 255.0) / 255.0;
    }
    return row / 255.0;
}

fn swatch_at(shallow: vec4<f32>, deep: vec4<f32>, v: f32, ocean: bool) -> vec4<f32> {
    let t = clamp(v * 64.0 - 0.5, 0.0, 63.0);
    let i0 = floor(t);
    return mix(
        swatch_row(shallow, deep, i0, ocean),
        swatch_row(shallow, deep, min(i0 + 1.0, 63.0), ocean),
        t - i0,
    );
}

// What the water shows at a pixel out of the view from under it, a = how much of that holds; so far
// off the waves lean the image by less than a pixel.
fn from_below(pixel: vec2<f32>, height: f32) -> vec4<f32> {
    let holds = water::mirror_holds(w.mist.mirror, height);
    if (holds <= 0.0) {
        return vec4<f32>(0.0);
    }
    let at = (pixel - view.viewport.xy) / view.viewport.zw;
    let image = textureSampleLevel(mirror, mirror_samp, vec2<f32>(1.0 - at.x, at.y), 0.0);
    return vec4<f32>(image.rgb, holds);
}

fn shade(in: FarVsOut) -> FarFsOut {
    let at = in.world_position.xz;
    let grain = max(length(dpdx(at)), length(dpdy(at)));
    let eye_z = -(view.view_from_world * vec4<f32>(in.world_position.xyz, 1.0)).z;
    let wall = w.fog_params.w;
    let open_sea = in.kind > 2.5;
    let alone = open_sea || in.bare == 1u;
    // With `waterDetail` it starts two yards inside the wall: both waters look alike there, and a
    // pixel's rounding left bright dashes between them.
    var inside = 0.0;
    if (w.wmo_fog_params.w > 0.0) {
        inside = 2.0;
    }
    if (wall > 0.0 && !alone && eye_z <= wall - inside) {
        discard;
    }

    var rgb = in.sheet.rgb;
    var alpha = 1.0;
    if (in.kind < 1.5 || open_sea) {
        let to_light = -normalize(w.light_sun.xyz);
        let primary = clamp(
            w.light_ambient.rgb + w.light_diffuse.rgb * max(to_light.y, 0.0),
            vec3<f32>(0.0),
            vec3<f32>(1.0),
        );
        var swatch = swatch_at(w.water_river[0], w.water_river[1], in.depth, false);
        if (in.kind > 0.5) {
            swatch = swatch_at(w.water_ocean[0], w.water_ocean[1], in.depth, true);
            if (w.wmo_fog_params.w > 0.0) {
                swatch = water::shelving(
                    swatch,
                    w.water_ocean[0],
                    w.water_ocean[1],
                    in.depth,
                    w.wmo_fog_params.w,
                );
            }
        }
        alpha = swatch.w;
        let to_view = normalize(view.world_position.xyz - in.world_position.xyz);
        let half_v = normalize(to_light + to_view);
        let sheen = w.light_spec.rgb * pow(max(half_v.y, 0.0), SHININESS);
        rgb = primary * swatch.rgb + in.sheet.rgb + (sheen + vec3<f32>(0.25)) * in.sheet.a;
        if (w.wmo_fog_params.w > 0.0) {
            let seen = water::from_afar(
                vec4<f32>(rgb, alpha),
                to_view,
                to_light,
                w.fog_color.rgb,
                w.sky_high.yzw,
                water::sun_colour(w.light_spec.rgb, w.light_diffuse.rgb, w.grade.x),
                in.kind > 0.5,
                w.wmo_fog_params.w,
                water::glints(at, globals.time, grain),
                from_below(in.clip_position.xy, in.world_position.y),
            );
            rgb = seen.rgb;
            alpha = seen.a;
        }
    }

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
    out.color = vec4<f32>(rgb, alpha);
    var depth = in.clip_position.z;
    if (wall > 0.0 && !alone) {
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
