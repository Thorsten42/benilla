// tortoise: a far view's landmarks (`benilla_world::far_view`): the large models and buildings
// past the far-clip wall, each the file's own surfaces in the pose it holds
// (`benilla_farview::landmark`). A model is lit as `wow_model.wgsl` lights a doodad, a building as
// it lights a group under the open sky, and both are fogged as the far terrain they stand on. The
// wall cuts the far copy and the detailed model along one plane, so each draws its own side.
//
// Deviation (tortoise, the `horizonDistance` CVar): the reference draws no model past `farclip`,
// because its horizon is an outline alone.
//
// A copy's largest surfaces keep their textures; the small ones of a building are one flat part,
// each surface in its texture's mean colour, which the mesh holds in its two UV sets.
//
// Deviation (tortoise, the `horizonDistance` CVar): past the wall a cutout eases from the
// reference's alpha test to a blend by its texel's alpha, because kilometres out a texel holds a
// leaf card's mean cover, which the test either cuts away whole (a bare crown) or keeps whole (a
// slab). The colour its mips mixed in from the cut texels is taken out again on the way.

import bevy_pbr::render::{
    mesh_functions,
    forward_io::Vertex,
    view_transformations::position_world_to_clip,
    mesh_view_bindings::view,
};
import benilla_assets::shaders::air;

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var albedo: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var albedo_samp: sampler;

struct FarObject {
    // x = a model's share of the sun, 1 on lit ground and 0.5 on shadowed, or 0 for a building
    // (lit by the plain light sum); y = unlit; z = a cutout; w = 0 opaque, 1 blended, 2 added,
    // 3 a tree's card (`benilla_farview::card`), blended.
    kind: vec4<f32>,
};
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var<uniform> o: FarObject;
// xyz = a cutout's colour where its alpha cuts, which its mips mix into the leaves' own.
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var<uniform> cut: vec4<f32>;

// The shared global light (`lighting::global_light`), mirrored up to the rows read here.
struct WowLight {
    light_ambient: vec4<f32>, // 0
    light_diffuse: vec4<f32>, // 1
    light_sun: vec4<f32>,     // 2 xyz = the sun's travel direction; w = directional enable
    light_spec: vec4<f32>,    // 3
    fog_color: vec4<f32>,     // 4 w = enable (>0.5 ⇒ blend)
    fog_params: vec4<f32>,    // 5 x = start yd; y = end yd; z = horizon yd; w = farclip wall
    // 6-12: the model lobe of the scene light, as `wow_model.wgsl` names its rows.
    sh_c10_r: vec4<f32>,
    sh_c10_g: vec4<f32>,
    sh_c10_b: vec4<f32>,
    sh_c13_r: vec4<f32>,
    sh_c13_g: vec4<f32>,
    sh_c13_b: vec4<f32>,
    sh_c16: vec4<f32>,
    _water: array<vec4<f32>, 4>, // 13-16
    grade: vec4<f32>,         // 17 yzw = the sun's constant term
    _rows: array<vec4<f32>, 3>, // 18-20
    _points: array<vec4<f32>, 512>,
    mist: air::Air,
};
@group(constants::MATERIAL_BIND_GROUP) @binding(90) var<storage, read> w: WowLight;

// The handover at the wall, as in `far_tile.wgsl`.
const FAR_OVERLAP: f32 = 33.0;
const FAR_DEPTH_PUSH: f32 = 0.999;

// A cutout's alpha test at the wall, the detailed models' 224/255, and the distance past the wall
// over which the test eases to a blend.
const ALPHA_KEY_NEAR: f32 = 0.8784314;
const ALPHA_KEY_EASE: f32 = 600.0;

struct FarVsOut {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) uv: vec2<f32>,
    // The lit vertex colour, clamped as the reference clamps it before the texel.
    @location(2) primary: vec4<f32>,
    // A flat part's colour of this surface, in the texel's place; white for a textured part.
    @location(3) @interpolate(flat) surface: vec3<f32>,
    // How thick the mist's banks are before this corner (`air::banked`).
    @location(4) bank: vec4<f32>,
}

struct FarFsOut {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
}

/// `wow_model.wgsl`'s exterior light at one vertex: a doodad's lobe at the intensity of the
/// ground it stands on, a building's ambient plus sun.
fn light_at(n: vec3<f32>) -> vec3<f32> {
    let l = -normalize(w.light_sun.xyz);
    let sum_nl = w.light_ambient.rgb + w.light_diffuse.rgb * max(dot(n, l), 0.0);
    let intensity = o.kind.x;
    if (intensity <= 0.0 || w.light_sun.w <= 0.5) {
        return sum_nl;
    }
    let quad = vec4<f32>(n.x * n.y, n.y * n.z, n.z * n.z, n.x * n.z);
    let x2y2 = n.x * n.x - n.y * n.y;
    let sun_dc = w.grade.yzw * intensity;
    return vec3<f32>(
        w.sh_c10_r.w + sun_dc.x
            + intensity * (dot(w.sh_c10_r.xyz, n) + dot(w.sh_c13_r, quad) + w.sh_c16.x * x2y2),
        w.sh_c10_g.w + sun_dc.y
            + intensity * (dot(w.sh_c10_g.xyz, n) + dot(w.sh_c13_g, quad) + w.sh_c16.y * x2y2),
        w.sh_c10_b.w + sun_dc.z
            + intensity * (dot(w.sh_c10_b.xyz, n) + dot(w.sh_c13_b, quad) + w.sh_c16.z * x2y2),
    );
}

@vertex
fn vertex(in: Vertex) -> FarVsOut {
    var out: FarVsOut;
    let world_from_local = mesh_functions::get_world_from_local(in.instance_index);
    out.world_position =
        mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(in.position, 1.0));
    out.clip_position = position_world_to_clip(out.world_position.xyz);
    out.uv = vec2<f32>(0.0);
@if(VERTEX_UVS_A)
    out.uv = in.uv;
    out.surface = vec3<f32>(1.0);
    // Only a flat part has a second UV set: red and green in the first, blue in the second.
@if(VERTEX_UVS_B)
    out.surface = vec3<f32>(in.uv, in.uv_b.x);
    var vcol = vec4<f32>(1.0);
@if(VERTEX_COLORS)
    vcol = in.color;
    var n = vec3<f32>(0.0, 1.0, 0.0);
@if(VERTEX_NORMALS)
    n = mesh_functions::mesh_normal_local_to_world(in.normal, in.instance_index);
    let lit = select(light_at(n), vec3<f32>(1.0), o.kind.y > 0.5);
    out.primary = vec4<f32>(clamp(vcol.rgb * lit, vec3<f32>(0.0), vec3<f32>(1.0)), vcol.a);
    out.bank = air::banked(
        w.mist, view.world_position.xyz, out.world_position.xyz - view.world_position.xyz);
    return out;
}

fn shade(in: FarVsOut) -> FarFsOut {
    let eye_z = -(view.view_from_world * vec4<f32>(in.world_position.xyz, 1.0)).z;
    let wall = w.fog_params.w;
    // A part that blends may not overlap its detailed model, or the band shows twice.
    let overlap = select(FAR_OVERLAP, 0.0, o.kind.w > 0.5);
    if (wall > 0.0 && eye_z <= wall - overlap) {
        discard;
    }
    let texel = textureSampleBias(albedo, albedo_samp, in.uv, view.mip_bias);
    var rgb = texel.rgb * in.surface;
    // What a blended part covers of its pixel.
    var cover = texel.a;
    if (o.kind.z > 0.5) {
        let out_there = clamp((eye_z - wall) / ALPHA_KEY_EASE, 0.0, 1.0);
        let keyed = step(ALPHA_KEY_NEAR, texel.a);
        cover = mix(keyed, texel.a, out_there);
        if (cover < 1.0 / 255.0) {
            discard;
        }
        // A mip is its leaves' colour by their cover plus the cut texels' by the rest.
        let leaves = (texel.rgb - (1.0 - texel.a) * cut.rgb) / max(texel.a, 1.0 / 16.0);
        rgb = mix(texel.rgb, clamp(leaves, vec3<f32>(0.0), vec3<f32>(1.0)), out_there);
    }
    // A card is blended by its cover, as a crown's own leaves are out there: its picture holds
    // the tree's mean colour where it is air, so a thin twig keeps its colour.
    let card = o.kind.w > 2.5;
    if (card && cover < 1.0 / 255.0) {
        discard;
    }
    rgb = rgb * in.primary.rgb;
    cover = cover * in.primary.a;
    var alpha = 1.0;
    // Glow fades into the haze by fading out: it is added to a frame already fogged. The blend adds
    // what is written here and keeps the frame under it.
    let glows = o.kind.w > 1.5 && !card;
    if (glows) {
        rgb = rgb * cover;
        alpha = 0.0;
    } else if (o.kind.w > 0.5) {
        alpha = cover;
    }
    if (w.fog_color.w > 0.5) {
        let none = vec3<f32>(0.0);
        if (w.mist.state.x > 0.5) {
            let eye = view.world_position.xyz;
            let haze =
                air::through(w.mist, w.fog_color.xyz, eye, in.world_position.xyz, eye_z, in.bank);
            rgb = rgb * haze.w + select(haze.rgb, none, glows);
        } else {
            let fog = select(w.fog_color.xyz, none, glows);
            let along = air::along(in.world_position.xyz - view.world_position.xyz, eye_z);
            rgb = mix(fog, rgb, air::far_visibility(w.fog_params, eye_z, along));
        }
    }

    var out: FarFsOut;
    // Raw gamma out; the frame decodes once, in the FFXGlow combine.
    out.color = vec4<f32>(rgb, alpha);
    var depth = in.clip_position.z;
    if (wall > 0.0) {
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
