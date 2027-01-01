// Terrain splat shader: a custom vertex and fragment stage on Bevy's StandardMaterial. Blends up to
// four tiled layers by a per-chunk alpha map, lit as the reference's fixed-function terrain:
//   diffuse  = clamp(ambient (row 1) + diffuse (row 0)·max(N·L, 0) + Σ point·att·N·L), evaluated
//     and clamped per vertex (GL T&L), Gouraud-interpolated, modulated 1× into the texture;
//   specular = clamp(row 9 · max(N·H, 0)^20) per vertex (local viewer), times the sheen mask (the
//     `_s` texture's per-texel alpha, blended like the colour), added after the modulate.
// A layer marked unlit in the file, the lava grounds', takes neither (`0x6bf3a9`).
// Evaluated per pixel, or unmasked, the near-white row 9 would wash lit ground to cream.
//
// Bevy's `VertexOutput` has no slot for the interpolated specular, so the vertex transform and IO
// struct are our own and `main_pass_post_lighting_processing` is dropped; fog is in-shader.

import bevy_pbr::render::{
    mesh_functions,
    forward_io::Vertex,
    view_transformations::position_world_to_clip,
    mesh_view_bindings::{
        view, globals, directional_shadow_textures, shadow_textures_comparison_sampler,
    },
};
import benilla_assets::shaders::air;
import benilla_assets::shaders::lamps;
import benilla_assets::shaders::shade;

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var layer_array: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var alpha_array: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var splat_samp: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(110) var shadow_array: texture_2d_array<f32>;

// Per-tile Vec4 uniforms, packed into one buffer (binding 106); the field order must match the Rust
// `TerrainExtension`. params.x = layer tiling factor; y = the moving layers' clock (1 running, 0
// standing); zw unused.
struct TerrainParams {
    params: vec4<f32>,
};
@group(constants::MATERIAL_BIND_GROUP) @binding(106) var<uniform> t: TerrainParams;

// The shared global light (`lighting::global_light`), updated in place once a frame; this mirrors
// its row layout, which must match.
struct WowLight {
    light_ambient: vec4<f32>, // rgb = row 1 ambient; w = Mod2x scale (×1).
    light_diffuse: vec4<f32>, // rgb = row 0 sun diffuse; w = clamp-light flag (>0.5 ⇒ saturate).
    light_sun: vec4<f32>,     // xyz = world-space sun travel direction (to-light = −xyz); w unused.
    light_spec: vec4<f32>,    // rgb = row 9 specular color; w = shininess (20). rgb == 0 disables.
    fog_color: vec4<f32>,     // rgb = row 7 fog (raw, gamma 0..1); w = enable (>0.5 ⇒ blend).
    fog_params: vec4<f32>,    // x = fog_start yd; y = fog_end yd; z unused; w = farclip wall.
    _sh: array<vec4<f32>, 6>, // rows 6-11: model SH coefficients, unread by terrain.
    sh_c16: vec4<f32>,        // row 12: xyz = the models' c16 quad band; w = the lamps' waver clock.
    _water: array<vec4<f32>, 4>, // rows 13-16: liquid swatches, unread by terrain.
    grade: vec4<f32>,         // row 17: reserved, layout only.
    _wmo_fog: vec4<f32>,      // row 18: interior fog, unread by terrain.
    cliff: vec4<f32>,         // row 19: z = the `cliffDetail` switch (>0.5 ⇒ on); the rest interior fog.
    // The dynamic point-light table (`global_light::build_light_data`): row 20 `.x` = live count,
    // then two rows per light, `[pos.xyz, range]` and `[rgb, 0]`.
    point_count: vec4<f32>,
    points: array<vec4<f32>, 512>,
    mist: air::Air,
    // tortoise: the wind in the ground cover (`benilla_world::breeze`), unread here.
    _breeze: array<vec4<f32>, 4>,
    // tortoise: the drawn shadows' frame (`shade.wesl`).
    shade: shade::Shade,
    // tortoise: the lamps round the eye (`lamps.wesl`).
    lamps: lamps::Lamps,
};
@group(constants::MATERIAL_BIND_GROUP) @binding(90) var<storage, read> wow_light: WowLight;

// The vertex-to-fragment payload; `specular` is clamped per vertex, then Gouraud-interpolated.
struct TerrainVsOut {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) uv_b: vec2<f32>,
    // Per slot the layer's array index and, from LAYER_MARKS_SHIFT up, its MCLY drawing marks.
    @location(4) @interpolate(flat) layers: vec4<u32>,
    @location(5) specular: vec3<f32>,
    // The Gouraud diffuse, summed and clamped per vertex as GL T&L does: an over-gamut light (a
    // carried torch is (1.4, 0.87, 0.40)) saturates one vertex and falls off linearly from it,
    // where clamping per pixel would pin a wide plateau at white.
    @location(6) primary: vec3<f32>,
    // The MCNR normal, read by the cliff projection and (tortoise) the lamps' light.
    @location(7) world_normal: vec3<f32>,
    // tortoise: how thick the mist's banks are before this corner (`air::banked`).
    @location(8) bank: vec4<f32>,
    // tortoise: the chunk's nearest lights, counted from 1 (0 ends them), for `fire_light`.
    @location(9) @interpolate(flat) fires: vec3<u32>,
}

// Terrain's point-light candidacy half-width (yd): `w + 10`, `w` being the chunk's bounding-sphere
// radius `sqrt(2·16.666666² + (zExtent/2)²)`, 23.570166 on flat ground (constant at `0x68dfac`).
// This takes the flat `w` everywhere, so steep chunks gather slightly narrower than the reference;
// the lights that differ are 33 yd out or more, where att ≈ 0.02.
const TERRAIN_REACH: f32 = 33.570166;

// The dynamic point-light term. The reference commits at most three point lights per draw, the
// nearest by squared distance to the receiving unit, into GL slots 1-3; terrain's unit is the MCNK
// chunk, so `anchor` is its cell centre. Candidacy is a 20-yd spatial-hash sweep over
// `[floor((c - w - 10)/20), floor((c + w + 10)/20)]`, a Chebyshev box (`w` is `chunk+0x68`,
// copied at `0x71bc47`) of half-width `w + 10`, at least `TERRAIN_REACH`. A committed light is
// diffuse only (the ambient and specular slots are zeroed at `0x71c7e3`), falls off as
// `1/(0.7·d + 0.03·d²)` on the vertex normal, and has no distance cutoff. The M2 lane in
// wow_model.wesl uses the packed per-light range: the lanes differ on purpose.
fn point_light_sum(P: vec3<f32>, N: vec3<f32>, anchor: vec3<f32>) -> vec3<f32> {
    let count = u32(wow_light.point_count.x);
    var sel = array<u32, 3>(0u, 0u, 0u);
    var sd = array<f32, 3>(1e30, 1e30, 1e30);
    for (var i = 0u; i < count; i = i + 1u) {
        let pos_range = wow_light.points[2u * i];
        let dv = pos_range.xyz - anchor;
        let d2 = dot(dv, dv);
        // The hash sweep is horizontal (the grid keys on WoW x/y = Bevy z/x) and has no vertical
        // bound; ranking below is the full 3-D distance, as `0x71bf90` does.
        if (max(abs(dv.x), abs(dv.z)) > TERRAIN_REACH) {
            continue;
        }
        if (d2 < sd[0]) {
            sd[2] = sd[1]; sel[2] = sel[1];
            sd[1] = sd[0]; sel[1] = sel[0];
            sd[0] = d2; sel[0] = i;
        } else if (d2 < sd[1]) {
            sd[2] = sd[1]; sel[2] = sel[1];
            sd[1] = d2; sel[1] = i;
        } else if (d2 < sd[2]) {
            sd[2] = d2; sel[2] = i;
        }
    }
    var sum = vec3<f32>(0.0);
    for (var s = 0u; s < 3u; s = s + 1u) {
        if (sd[s] > 9.9e29) {
            break;
        }
        let pos_range = wow_light.points[2u * sel[s]];
        let to_light = pos_range.xyz - P;
        let d = length(to_light);
        let atten = 1.0 / (0.7 * d + 0.03 * d * d);
        let nl = max(dot(N, to_light / max(d, 1e-4)), 0.0);
        sum += wow_light.points[2u * sel[s] + 1u].rgb * (atten * nl);
    }
    return sum;
}

// tortoise: whether Lamp Light is on (the lamps' waver clock runs, whether or not one is in reach).
// Then the ground takes the models' own lights at the pixel, by `fire_light`, not at its corners:
// a fire standing on a corner lit the cells round it to a square.
fn fires_at_pixel() -> bool {
    return wow_light.sh_c16.w > 0.5;
}

// tortoise: the lights `point_light_sum` picks for the chunk round `anchor`, nearest first and
// counted from 1.
fn nearest_fires(anchor: vec3<f32>) -> vec3<u32> {
    let count = u32(wow_light.point_count.x);
    var sel = vec3<u32>(0u);
    var sd = vec3<f32>(1e30);
    for (var i = 0u; i < count; i = i + 1u) {
        let dv = wow_light.points[2u * i].xyz - anchor;
        let d2 = dot(dv, dv);
        if (max(abs(dv.x), abs(dv.z)) > TERRAIN_REACH) {
            continue;
        }
        if (d2 < sd.x) {
            sd = vec3<f32>(d2, sd.xy);
            sel = vec3<u32>(i + 1u, sel.xy);
        } else if (d2 < sd.y) {
            sd = vec3<f32>(sd.x, d2, sd.y);
            sel = vec3<u32>(sel.x, i + 1u, sel.y);
        } else if (d2 < sd.z) {
            sd.z = d2;
            sel.z = i + 1u;
        }
    }
    return sel;
}

// tortoise: those lights at a pixel, by `point_light_sum`'s falloff. Near a light the ground takes
// some even where it is hardly turned to it, as a fire a foot off the snow shines on it; from 16
// yards on, where the next chunk may not have the light, the law is the corners'. A light past
// full keeps its hue.
fn fire_light(fires: vec3<u32>, at: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    for (var s = 0u; s < 3u; s = s + 1u) {
        let i = fires[s];
        if (i == 0u) {
            break;
        }
        let to = wow_light.points[2u * i - 2u].xyz - at;
        let d = max(length(to), 0.05);
        let turned = dot(n / max(length(n), 1e-4), to / d);
        let facing = mix(
            max((turned + 0.35) / 1.35, 0.0),
            max(turned, 0.0),
            smoothstep(6.0, 16.0, d),
        );
        let light = wow_light.points[2u * i - 1u].rgb * (facing / (0.7 * d + 0.03 * d * d));
        let most = max(max(light.r, light.g), light.b);
        sum += light / sqrt(1.0 + most * most);
    }
    return sum;
}

// tortoise: the lamps' light on a surface at `at` that faces `n` (`lamps.wesl`): the lamps of the
// point's cell, up to eight. Nothing while there are none.
fn lamp_light(at: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    if (wow_light.lamps.state.x < 0.5) {
        return vec3<f32>(0.0);
    }
    let c = lamps::cell(wow_light.lamps.state, wow_light.lamps.grid, at);
    if (c < 0) {
        return vec3<f32>(0.0);
    }
    let row = wow_light.lamps.cells[c];
    var sum = vec3<f32>(0.0);
    for (var k = 0u; k < 8u; k = k + 1u) {
        let pair = u32(row[k / 2u]);
        let i = select(pair & 1023u, pair >> 10u, (k & 1u) == 1u);
        if (i == 0u) {
            break;
        }
        let place = wow_light.lamps.table[2u * i - 2u];
        let light = wow_light.lamps.table[2u * i - 1u];
        sum += lamps::glow(wow_light.lamps.grid, place, light, at, n)
            * lamps::waver(place, light, wow_light.lamps.grid.w, wow_light.sh_c16.w);
    }
    return sum;
}

// The MCNK chunk cell centre under a world point: the reference's light anchor, the chunk's world
// AABB centre `CMapChunk+0x5c..0x64` (written by `0x6b0e50`). The grid is fixed world-wide (chunk
// 533.33333/16 yd, half-extent 32 tiles) and symmetric, and WoW x/y are Bevy −z/−x, so snapping
// Bevy x/z lands on the same cells; wow_model.wesl mirrors it for clutter.
// The anchor height is the vertex's own y, not the chunk's mid-height `(minH + maxH)/2`, so on
// relief one chunk's vertices can select different lights: the per-chunk constant is not plumbed
// to the vertex stage. On flat ground the two agree.
fn mcnk_cell_anchor(P: vec3<f32>) -> vec3<f32> {
    let cell = 533.33333 / 16.0;
    let half = 32.0 * 533.33333;
    let ix = floor((half + P.x) / cell);
    let iz = floor((half + P.z) / cell);
    return vec3<f32>((ix + 0.5) * cell - half, P.y, (iz + 0.5) * cell - half);
}

@vertex
fn vertex(in: Vertex) -> TerrainVsOut {
    var out: TerrainVsOut;
    let world_from_local = mesh_functions::get_world_from_local(in.instance_index);
    out.world_position =
        mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(in.position, 1.0));
    out.clip_position = position_world_to_clip(out.world_position.xyz);
    let world_normal = mesh_functions::mesh_normal_local_to_world(in.normal, in.instance_index);
    out.uv = in.uv;
    out.uv_b = in.uv_b;
    out.layers = vec4<u32>(round(in.color));

    // Sun specular per vertex: white material, row-9 colour, shininess `light_spec.w` (20), local
    // viewer; clamped here, then Gouraud-interpolated.
    let n = normalize(world_normal);
    out.world_normal = n;
    let l = -normalize(wow_light.light_sun.xyz); // to-light (the sun travels along +light_sun)
    let v = normalize(view.world_position.xyz - out.world_position.xyz); // to-eye (local viewer)
    let h = normalize(l + v);
    let ndoth = max(dot(n, h), 0.0);
    out.specular = clamp(wow_light.light_spec.rgb * pow(ndoth, wow_light.light_spec.w), vec3<f32>(0.0), vec3<f32>(1.0))
        * lamps::gleam(wow_light.sh_c16.w, wow_light.light_diffuse.rgb);

    // The whole diffuse sum on the MCNR normal, clamped per vertex: ambient, sun N·L, and the
    // chunk's three nearest point lights with their over-gamut colours raw.
    let ndotl = max(dot(n, l), 0.0);
    let anchor = mcnk_cell_anchor(out.world_position.xyz);
    var points = vec3<f32>(0.0);
    out.fires = vec3<u32>(0u);
    if (fires_at_pixel()) {
        out.fires = nearest_fires(anchor);
    } else {
        points = point_light_sum(out.world_position.xyz, n, anchor);
    }
    out.primary = clamp(
        wow_light.light_ambient.rgb + wow_light.light_diffuse.rgb * ndotl + points,
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );
    // tortoise: the mist's banks before this surface, worked out at its corners (`air::banked`).
    out.bank = air::banked(
        wow_light.mist, view.world_position.xyz, out.world_position.xyz - view.world_position.xyz);
    return out;
}

// The marks a layer is drawn by, MCLY's low flag byte: bits 0-2 the way a moving texture goes, 3-5
// its speed, 6 that it moves, 7 that the layer is unlit. The shift is `benilla_assets::adt`'s.
const LAYER_MARKS_SHIFT: u32 = 12u;
const LAYER_WAY: u32 = 0x07u;
const LAYER_MOVES: u32 = 0x40u;
const LAYER_UNLIT: u32 = 0x80u;

// How a moving layer's texture is seen to go, in repeats a second (east, south) as the chunk's UV
// runs: one of eight ways, from north clockwise (`0x867918`), at one repeat in 64, 48, 32, 16, 8, 4,
// 2 or 1 seconds (`0x86c318`).
fn layer_flow(marks: u32) -> vec2<f32> {
    if ((marks & LAYER_MOVES) == 0u) {
        return vec2<f32>(0.0);
    }
    var ways = array<vec2<f32>, 8>(
        vec2<f32>(0.0, -1.0),
        vec2<f32>(1.0, -1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(-1.0, 1.0),
        vec2<f32>(-1.0, 0.0),
        vec2<f32>(-1.0, -1.0),
    );
    var seconds = array<f32, 8>(64.0, 48.0, 32.0, 16.0, 8.0, 4.0, 2.0, 1.0);
    return ways[marks & LAYER_WAY] / seconds[(marks >> 3u) & 7u];
}

fn flow_clock() -> f32 {
    return globals.time * t.params.y;
}

// Where a layer is looked up, from where it lies (`0x6bf3b2`): against its flow. The reference
// counts the seconds of each way, and a count going south or east starts over at 64 (`0x66fe35`).
// Whole repeats show nothing, so the part of one is enough; Bevy's clock starts over each hour, a
// step of half a repeat at most.
fn layer_motion(marks: u32) -> vec2<f32> {
    let flow = layer_flow(marks);
    let clock = flow_clock();
    return -fract(flow * select(vec2<f32>(clock), vec2<f32>(clock % 64.0), flow > vec2<f32>(0.0)));
}

// Deviation (tortoise, the `cliffDetail` CVar): the reference lays every layer straight down, eight
// repeats to a chunk, so on a steep slope a repeat is stretched along the fall line, fourfold at
// 75°. With the switch on, steep ground takes its layers from the side: on the vertical planes the
// slope faces, at the same repeat length, with a larger look at the same texture coming in with
// distance, where the small repeat blurs to one colour.
const CLIFF_START: f32 = 0.30; // 1 - normal.y where the side projection starts, about 45°
const CLIFF_FULL: f32 = 0.55;  // and where it is all there is, about 63°
const CLIFF_FAR_SCALE: f32 = 4.0;   // the larger look's repeat length, in small ones
const CLIFF_FAR_NEAR: f32 = 60.0;   // yd from the eye where the larger look starts
const CLIFF_FAR_FULL: f32 = 200.0;  // and where it reaches its weight
const CLIFF_FAR_WEIGHT: f32 = 0.5;

// One steep fragment's side coordinates and their gradients, taken before any branch: `x` is the
// plane an east or west slope faces, `z` a north or south one's.
struct CliffPlanes {
    x_uv: vec2<f32>,
    z_uv: vec2<f32>,
    x_dx: vec2<f32>,
    x_dy: vec2<f32>,
    z_dx: vec2<f32>,
    z_dy: vec2<f32>,
    x_weight: f32,
    far: f32,
    // The way down the slope, (east, south).
    downhill: vec2<f32>,
}

// One layer from the side: both planes by their weight, then the larger look over them. A moving
// layer goes along a plane as it does on the ground, and down it as far as its way leads downhill.
fn cliff_layer(c: CliffPlanes, layer: i32, marks: u32) -> vec4<f32> {
    var near = vec4<f32>(0.0);
    var wide = vec4<f32>(0.0);
    let k = 1.0 / CLIFF_FAR_SCALE;
    let gone = -layer_flow(marks) * flow_clock();
    let fall = dot(gone, c.downhill);
    let x_uv = c.x_uv + vec2<f32>(gone.y, fall);
    let z_uv = c.z_uv + vec2<f32>(gone.x, fall);
    if (c.x_weight > 0.0) {
        near += c.x_weight * textureSampleGrad(layer_array, splat_samp, x_uv, layer, c.x_dx, c.x_dy);
        if (c.far > 0.0) {
            wide += c.x_weight * textureSampleGrad(layer_array, splat_samp, x_uv * k, layer, c.x_dx * k, c.x_dy * k);
        }
    }
    if (c.x_weight < 1.0) {
        near += (1.0 - c.x_weight) * textureSampleGrad(layer_array, splat_samp, z_uv, layer, c.z_dx, c.z_dy);
        if (c.far > 0.0) {
            wide += (1.0 - c.x_weight) * textureSampleGrad(layer_array, splat_samp, z_uv * k, layer, c.z_dx * k, c.z_dy * k);
        }
    }
    return mix(near, wide, c.far);
}

@fragment
fn fragment(in: TerrainVsOut) -> @location(0) vec4<f32> {
    // The far-clip wall: the reference clips the detailed world per pixel at its far plane
    // (`farclip`, about 777 yd). Discard beyond `fog_params.w` (0 disables) on planar eye-Z.
    if (wow_light.fog_params.w > 0.0) {
        let clip_z = -(view.view_from_world * vec4<f32>(in.world_position.xyz, 1.0)).z;
        if (clip_z > wow_light.fog_params.w) {
            discard;
        }
    }

    // Per-chunk array indices baked per vertex, COLOR the 4 layers and UV1.x the alpha, which is
    // constant across a chunk and so interpolates back to the integer.
    let li = vec4<i32>(in.layers & vec4<u32>((1u << LAYER_MARKS_SHIFT) - 1u));
    let marks = in.layers >> vec4<u32>(LAYER_MARKS_SHIFT);
    let ai = i32(round(in.uv_b.x));

    let tiled = in.uv * t.params.x;
    // `.a` is the `_s` texture's sheen mask, 0 without an `_s`. `view.mip_bias` undoes the coarser
    // mip a render scale below 1 picks; the alpha and shadow arrays have one mip, so only the
    // layers take it.
    var s0 = textureSampleBias(layer_array, splat_samp, tiled + layer_motion(marks.x), li.x, view.mip_bias);
    var s1 = textureSampleBias(layer_array, splat_samp, tiled + layer_motion(marks.y), li.y, view.mip_bias);
    var s2 = textureSampleBias(layer_array, splat_samp, tiled + layer_motion(marks.z), li.z, view.mip_bias);
    var s3 = textureSampleBias(layer_array, splat_samp, tiled + layer_motion(marks.w), li.w, view.mip_bias);
    // The alpha and shadow maps (one untiled 64² grid per chunk) share the layers' repeat sampler,
    // so a linear footprint at a chunk edge would wrap to the far edge; a half-texel inset clamps.
    let auv = clamp(in.uv, vec2<f32>(0.5 / 64.0), vec2<f32>(1.0 - 0.5 / 64.0));
    let a = textureSample(alpha_array, splat_samp, auv, ai);

    // The cliff projection, off by default. The horizontal axis is the chunk UV's own (u east, v
    // south), whose whole repeats per chunk keep it seamless; the vertical one is the height at the
    // same repeat length, downward as v runs.
    let up = in.world_position.y * t.params.x * (16.0 / 533.33333);
    let side = vec3<f32>(tiled, -up);
    let side_dx = dpdx(side) * exp2(view.mip_bias);
    let side_dy = dpdy(side) * exp2(view.mip_bias);
    if (wow_light.cliff.z > 0.5) {
        let n = normalize(in.world_normal);
        let steep = smoothstep(CLIFF_START, CLIFF_FULL, 1.0 - n.y);
        if (steep > 0.0) {
            let facing = pow(abs(n.xz), vec2<f32>(4.0));
            let eye = distance(view.world_position.xyz, in.world_position.xyz);
            var c: CliffPlanes;
            c.x_uv = side.yz;
            c.z_uv = side.xz;
            c.x_dx = side_dx.yz;
            c.x_dy = side_dy.yz;
            c.z_dx = side_dx.xz;
            c.z_dy = side_dy.xz;
            c.x_weight = facing.x / max(facing.x + facing.y, 1e-6);
            c.far = CLIFF_FAR_WEIGHT * smoothstep(CLIFF_FAR_NEAR, CLIFF_FAR_FULL, eye);
            c.downhill = normalize(n.xz);
            s0 = mix(s0, cliff_layer(c, li.x, marks.x), steep);
            if (a.r > 0.0) { s1 = mix(s1, cliff_layer(c, li.y, marks.y), steep); }
            if (a.g > 0.0) { s2 = mix(s2, cliff_layer(c, li.z, marks.z), steep); }
            if (a.b > 0.0) { s3 = mix(s3, cliff_layer(c, li.w, marks.w), steep); }
        }
    }

    // An unlit layer sends its whole chunk down the reference's path of a pass a layer
    // (`0x6bef73`), its own pass with lighting off (`0x6bf3a9`): a white primary and no secondary in
    // the program its neighbours take (`terrainp_s.bls`). So the lit layers' share of the blend is
    // kept apart from the unlit ones'.
    let lit = select(vec4<f32>(1.0), vec4<f32>(0.0), (marks & vec4<u32>(LAYER_UNLIT)) != vec4<u32>(0u));
    var color = s0.rgb * lit.x;
    color = mix(color, s1.rgb * lit.y, a.r);
    color = mix(color, s2.rgb * lit.z, a.g);
    color = mix(color, s3.rgb * lit.w, a.b);
    var bright = s0.rgb * (1.0 - lit.x);
    bright = mix(bright, s1.rgb * (1.0 - lit.y), a.r);
    bright = mix(bright, s2.rgb * (1.0 - lit.z), a.g);
    bright = mix(bright, s3.rgb * (1.0 - lit.w), a.b);

    // The sheen mask, blended with the colour's splat weights (the fragment program's
    // `secondary · texture[0].w`).
    var specmask = s0.a * lit.x;
    specmask = mix(specmask, s1.a * lit.y, a.r);
    specmask = mix(specmask, s2.a * lit.z, a.g);
    specmask = mix(specmask, s3.a * lit.w, a.b);

    // tortoise: the lamps' light and the fires', at the pixel.
    let primary = in.primary + lamps::rest(
        in.primary,
        lamp_light(in.world_position.xyz, in.world_normal)
            + fire_light(in.fires, in.world_position.xyz, in.world_normal),
    );

    // MCSH baked shadow. With `pixelShaders` and `specular` on, terrain is one pass through
    // `terrainp_s.bls`, which reads the MCSH bit from the blend texture's alpha (1 lit, 0 shadowed)
    // and uses it twice, below; with them off the reference draws a separate ambient-tint overlay.
    // Our `shadow_array` is 255 shadowed, 0 lit; a chunk with no MCSH map (`uv_b.y < 0`) is lit.
    // The sample runs unconditionally, at layer 0 for a chunk with none, and `si` selects after:
    // implicit derivatives need uniform control flow, and `si` is a varying.
    let si = in.uv_b.y;
    let mcsh = textureSample(shadow_array, splat_samp, auv, max(i32(round(si)), 0)).r;
    // tortoise: the drawn shadows, by the same law (a chunk without a baked map is -1, lit).
    let shadow_lit = shade::on_ground(
        wow_light.shade,
        directional_shadow_textures,
        shadow_textures_comparison_sampler,
        in.world_position.xyz,
        select(-1.0, 1.0 - mcsh, si >= 0.0),
        in.clip_position,
    );

    // The `terrainp_s.bls` combine, then an LDR clamp:
    //   diffuse  = tex · primary · (0.3·shadow + 0.7)   (a flat −30% in shadow, no tint; an unlit
    //                                                     layer's primary is white)
    //   specular = sheen · mask · shadow                 (none in shadow)
    // tortoise: with drawn shadows by day, the sun's own law (`shade::sunlight`).
    let sun = shade::sunlight(wow_light.shade, in.world_position.xyz, shadow_lit);
    let diffuse_term = shade::shone(color * primary + bright, sun);
    let spec_term = in.specular * specmask * shadow_lit;
    var tuned = clamp(diffuse_term + spec_term, vec3<f32>(0.0), vec3<f32>(1.0));

    // Gamma-space GL_LINEAR fog on planar eye-Z, as the reference computes `fogcoord`, not radial
    // distance. Per pixel matches its per-vertex fog, since a linear factor interpolates exactly.
    if (wow_light.fog_color.w > 0.5) {
        let eye_z = -(view.view_from_world * vec4<f32>(in.world_position.xyz, 1.0)).z;
        if (wow_light.mist.state.x > 0.5) {
            tuned = air::seen(
                wow_light.mist,
                wow_light.fog_color.xyz,
                view.world_position.xyz,
                in.world_position.xyz,
                eye_z,
                tuned,
                in.bank,
            );
        } else {
            let factor = air::ramp(wow_light.fog_params.xy, eye_z);
            tuned = mix(wow_light.fog_color.xyz, tuned, factor);
        }
    }

    // Raw gamma out: the framebuffer holds gamma bytes and blends in gamma like the reference's;
    // the frame's one decode is the FFXGlow combine.
    return vec4<f32>(tuned, 1.0);
}
