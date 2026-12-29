// Liquid shader, one arm per reference liquid renderer:
//   ADT MCLQ river/ocean (`0x6851b0`/`0x685010`): `ocean0_s.bls`, the depth swatch on stage 0 and
//     the animated sheet on stage 1; the only arm with a depth ramp.
//   WMO MLIQ water (`0x6b62e0` category 0), split on `MOGP.flags & 0x48`: exterior `0x6b6630`
//     binds `MapObjExtWater0.bls`, interior `0x6b6420` is fixed-function and unlit.
//   Magma/slime (`0x6b68f0` WMO, `0x68dca0` ADT): the sheet is the opaque body.
//
// The ADT combine, `Shaders\Pixel\ocean0_s.bls` (0.25 is the program's own `PARAM`):
//   rgb   = primary·colorTex.rgb + detail.rgb + (secondary + 0.25)·detail.a
//   alpha = colorTex.a
// colorTex is the depth swatch off the zone's `Light.dbc` water bands (IntBand 16/17 river/lake,
// 14/15 ocean), rebuilt every frame (`0x680b90`, refill `0x58acd0`); detail is the `lake_a` or
// `ocean_h` frame, near-black RGB and the ripple in alpha, which its authored mips fade with
// distance, so the sampler's mips and anisotropy matter; primary is the lit default white vertex
// (`glColorMaterial`); secondary is the sun sheen.
// The ADT water alpha is the swatch's own: the `0xc7fbc0` LUT texture binds only behind
// `[0xc800ec]` (`0x685244`-`0x685257`), which never holds one (its one store, `0x68c7f8`, is 0).
// Deviation: the `specular`/`pixelShaders` = 1 leg, because it is the one the reference install
// runs; both CVars (`0x6886a0`/`0x688712`) default to 0, where water has no program, no specular, a
// plain ADD combine and no blend. An active ARB program bypasses the texture environment.
//
// Culling is off for every kind: all four reference liquid passes disable GL_CULL_FACE. Water
// blends with depth write off; magma and slime are opaque and write depth. Output is raw gamma.

import bevy_pbr::render::{
    mesh_functions,
    forward_io::Vertex,
    view_transformations::position_world_to_clip,
    mesh_view_bindings::{view, globals},
};
import benilla_assets::shaders::air;
import benilla_assets::shaders::water;

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var frames: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var frames_samp: sampler;

struct LiquidParams {
    // x = fullbright (magma/slime); y = ocean swatch; z = interior fog; w = sun-sheen shininess.
    kind: vec4<f32>,
    // x = renderer (`LiquidPath`): 0 = ADT MCLQ, 1 = WMO exterior, 2 = WMO interior; yzw reserved.
    path: vec4<f32>,
    // y = frame count; z = scroll flag (WMO magma/slime only, liquid nibbles 6/7); w = clock
    // enable (0 on a deterministic run).
    anim: vec4<f32>,
};
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var<uniform> w: LiquidParams;

// The prefix of the shared global light (`lighting::global_light`); it must match row for row.
struct WowLight {
    light_ambient: vec4<f32>,      // 0  rgb = ambient; w = Mod2x scale
    light_diffuse: vec4<f32>,      // 1  rgb = sun diffuse; w = clamp flag
    light_sun: vec4<f32>,          // 2  xyz = sun travel direction (to-light = −xyz)
    light_spec: vec4<f32>,         // 3  rgb = row-9 specular colour; w = terrain shininess, unread
    fog_color: vec4<f32>,          // 4  rgb = scene fog (block 1, gamma 0..1); w = enable (>0.5)
    fog_params: vec4<f32>,         // 5  x = start yd; y = end yd; w = the farclip wall
    _sh: array<vec4<f32>, 6>,      // 6-11  model SH coefficients, unread here
    _sh_c16: vec4<f32>,            // 12
    water_river: array<vec4<f32>, 2>, // 13-14 river/lake shallow, deep (IntBand 16/17); w = alpha
    water_ocean: array<vec4<f32>, 2>, // 15-16 ocean shallow, deep (IntBand 14/15); w = alpha
    grade: vec4<f32>,              // 17 x = how far it is night (0 by day), the rest unread
    wmo_fog_color: vec4<f32>,      // 18 rgb = interior fog (block 2); w = enable
    wmo_fog_params: vec4<f32>,     // 19 x = start yd; y = end yd; w = `waterDetail` (tortoise)
    sky_high: vec4<f32>,           // 20 yzw = the sky under its zenith (tortoise); x unread
    _points: array<vec4<f32>, 512>,
    mist: air::Air,
};
@group(constants::MATERIAL_BIND_GROUP) @binding(90) var<storage, read> wow_light: WowLight;
// tortoise: the frame before the water (`water_scene.wesl`): rgb its colour, a each surface's
// distance from the eye in yards, 60000 for open sky and under 0 while there is no copy.
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var scene: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var scene_samp: sampler;

struct LiquidVsOut {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) depth: f32,
    // The sun sheen, per vertex and interpolated, as the reference's fixed-function stage does.
    @location(4) secondary_vtx: vec3<f32>,
    // A WMO interior pool's `MOMT.diffColor`, as its reference vertex carries; white elsewhere.
    @location(5) vcolor: vec4<f32>,
    // `MeshTag` bit 30: the room's per-frame interior-fog gate, the reference's `[0xca7f00]`.
    @location(6) @interpolate(flat) room_fog: u32,
    // tortoise: how thick the mist's banks are before this corner (`air::banked`).
    @location(7) bank: vec4<f32>,
}

// Sun sheen (`secondary`): the Blinn highlight `light_spec.rgb · (N·H)^shininess`.
fn sun_sheen(world_normal: vec3<f32>, world_pos: vec3<f32>) -> vec3<f32> {
    let n = normalize(world_normal);
    let to_light = -normalize(wow_light.light_sun.xyz);
    // Local viewer, per vertex: the reference sets `GL_LIGHT_MODEL_LOCAL_VIEWER = 1` at `0x59cf89`.
    let to_view = normalize(view.world_position.xyz - world_pos);
    let half_v = normalize(to_light + to_view);
    let ndoth = max(dot(n, half_v), 0.0);
    // No `N·L > 0` specular gate: the sun stays between +20° and +37° (`DayNight::SetDirection`),
    // so N·L on the flat up normal is always > 0. Shininess is water's own (6.0, `[0x8102e8]`) and
    // material specular is white (`SetRenderState(3, 0xffffffff)`). The reference's specular light
    // colour (`CGLight+0x48` to `glLightfv(GL_SPECULAR)`) is not pinned; row 9 stands in for it.
    return wow_light.light_spec.rgb * pow(ndoth, max(w.kind.w, 1.0));
}

fn anim_time() -> f32 {
    return w.anim.w * globals.time;
}

// The 24 fps flip, 30 frames over 1.25 s (`0x68aac0`), floored to a whole frame.
fn frame_layer() -> i32 {
    return i32(floor(anim_time() * 24.0) % max(w.anim.y, 1.0));
}

fn apply_scroll(uv: vec2<f32>) -> vec2<f32> {
    // Magma/slime scroll (liquid nibbles 6/7): the reference's stage-0 texture matrix (`0x6b68f0`,
    // pushed at `0x6b6ae3`) translates v by `fmod(t, 10) · 0.1` (rate `[0x801620]`, period
    // `[0x80e5a0]`), continuously; its phase is machine uptime, so only rate and period match.
    // REPEAT wrapping hides the reset.
    return vec2<f32>(uv.x, uv.y + w.anim.z * fract(anim_time() / 10.0));
}

// Planar eye-Z GL_LINEAR fog in gamma space, as terrain.wesl; GL_FOG defaults on (`0x593bf0`) and
// no liquid pass turns it off. Block 1 (`+0x70/74/78`) is the scene fog (`0x66ff20`); block 2
// (`+0x80/84/88`) is the interior haze, eased toward the MFOG or zone target over about 4 s
// (`0x6cf054`). Only the WMO geometry pass (`0x6b51d9`/`0x6b51ea`) and the WMO liquid pass
// (`0x6b6323` to `0x6b6342`) submit block 2, under the room gate `[0xca7f00]`: `w.kind.z` is its
// static half (`MOGI & 0x48`), `room_fog` the per-frame half.
fn apply_fog(rgb: vec3<f32>, world_pos: vec3<f32>, room_fog: u32, bank: vec4<f32>) -> vec3<f32> {
    var fog_color = wow_light.fog_color;
    var fog_span = wow_light.fog_params.xy;
    let in_room = w.kind.z > 0.5 && room_fog != 0u;
    if (in_room) {
        fog_color = wow_light.wmo_fog_color;
        fog_span = wow_light.wmo_fog_params.xy;
    }
    if (fog_color.w <= 0.5) {
        return rgb;
    }
    let eye_z = -(view.view_from_world * vec4<f32>(world_pos, 1.0)).z;
    if (wow_light.mist.state.x > 0.5 && !in_room) {
        let eye = view.world_position.xyz;
        return air::seen(wow_light.mist, fog_color.xyz, eye, world_pos, eye_z, rgb, bank);
    }
    return mix(fog_color.xyz, rgb, air::ramp(fog_span, eye_z));
}

@vertex
fn vertex(in: Vertex) -> LiquidVsOut {
    var out: LiquidVsOut;
    let world_from_local = mesh_functions::get_world_from_local(in.instance_index);
    out.world_position =
        mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(in.position, 1.0));
    // tortoise: with `waterDetail` the map's water rises and falls with the swell (the reference's
    // sheet is flat): the sea by a quarter of a yard, a lake or river by a tenth.
    if (wow_light.wmo_fog_params.w > 0.0 && w.path.x < 0.5 && w.kind.x < 0.5) {
        var calm_v = 0.42;
        if (w.kind.y > 0.5) {
            calm_v = 1.0;
        }
        // Flat again at the far-clip wall, where a far view's water goes on: seen from the side a
        // sheet a hand too low ends yards before the wall, and the ground showed through.
        var ends = 0.0;
        if (wow_light.fog_params.w > 0.0) {
            let off = -(view.view_from_world * vec4<f32>(out.world_position.xyz, 1.0)).z;
            ends = smoothstep(0.5, 0.9, off / wow_light.fog_params.w);
        }
        out.world_position.y += swell(out.world_position.xz, anim_time(), calm_v).x
            * min(wow_light.wmo_fog_params.w, 1.0) * (1.0 - ends);
    }
    out.clip_position = position_world_to_clip(out.world_position.xyz);
    out.world_normal = mesh_functions::mesh_normal_local_to_world(in.normal, in.instance_index);
    out.uv = in.uv;
    @if(VERTEX_COLORS)
    out.vcolor = in.color;
    @else
    out.vcolor = vec4<f32>(1.0);
    // Depth coordinate V (0..1) in UV1.x: the swatch row on ADT water, the alpha ramp on WMO.
    out.depth = in.uv_b.x;
    out.secondary_vtx = sun_sheen(out.world_normal, out.world_position.xyz);
    // ADT surfaces carry no `MeshTag`, so they take the scene fog.
    out.room_fog = mesh_functions::get_tag(in.instance_index) & 0x40000000u;
    // tortoise: the mist's banks before this surface, worked out at its corners (`air::banked`).
    out.bank = air::banked(wow_light.mist, out.world_position.xyz - view.world_position.xyz);
    return out;
}

// ── The ADT depth swatch ─────────────────────────────────────────────────────────────────────
//
// `0x68a830` fills an 8×64 texture, each row the same across its 8 columns, with an exact
// byte-space integer accumulator, `row(i) = c0 + floor(i * (c1 - c0) / 64)` for i = 0..63, so
// row 63 stops short of the deep endpoint. On the ocean (selector 0) the last row's HSV value is
// scaled by 0.9 (`0x68aa13`, `[0x8102ec]`), which `floor(0.9 * byte)` reproduces within 1/255,
// and its alpha is forced to 255 (`0x7bbec0`/`0x7bbec8`). Sampling is LINEAR, no mip, clamped
// (flags `0x201`), so V maps to texel `V*64 - 0.5` and the ocean darkening ramps over the last
// 1/64 of V. The WMO arms use the 256-entry ramp `0xca7f10` instead, which a plain lerp
// reproduces.
fn swatch_row(shallow: vec4<f32>, deep: vec4<f32>, i: f32, ocean: bool) -> vec4<f32> {
    // RGB endpoints are bytes already (`0x68a8fb`/`0x68a902`), so they round back exactly; alpha
    // endpoints are `LightParams` floats the reference quantizes with `floor(v*255)`.
    let c0 = vec4<f32>(round(shallow.rgb * 255.0), floor(shallow.w * 255.0));
    let c1 = vec4<f32>(round(deep.rgb * 255.0), floor(deep.w * 255.0));
    let row = c0 + floor(i * (c1 - c0) / 64.0);
    if ocean && i >= 63.0 {
        return vec4<f32>(floor(row.rgb * 0.9), 255.0) / 255.0;
    }
    return row / 255.0;
}

/// The swatch sampled at depth coord `v`, LINEAR across the two rows it falls between.
fn swatch_at(shallow: vec4<f32>, deep: vec4<f32>, v: f32, ocean: bool) -> vec4<f32> {
    let t = clamp(v * 64.0 - 0.5, 0.0, 63.0);
    let i0 = floor(t);
    return mix(
        swatch_row(shallow, deep, i0, ocean),
        swatch_row(shallow, deep, min(i0 + 1.0, 63.0), ocean),
        t - i0,
    );
}

// ── tortoise: waves, the sky's mirror image and the sun's glitter (`waterDetail`) ────────────
//
// Deviation (tortoise, `waterDetail` above 0): the reference's water is a flat sheet with one
// scrolling ripple texture and a sheen worked out at its corners, because that is all 1.12 draws;
// with the setting the sheet carries waves worked out at every pixel, mirrors the sky by the
// angle of view and glitters under the sun. At 0 none of this runs.
//
// The waves are noise, not trains of sines: a sum of sines shows a lattice from above. Each octave
// is value noise over a lattice of cells that is stretched along the crests, turned a little
// against the octave before and folded into ridges, so a crest is a line and a trough is broad.
// An octave whose cells are smaller than three pixels on screen fades out.
fn wave_hash(i: vec2<i32>) -> f32 {
    var n = (bitcast<u32>(i.x) * 0x27d4eb2du) ^ (bitcast<u32>(i.y) * 0x165667b1u);
    n = (n ^ (n >> 15u)) * 0x2c1b3c6du;
    n = (n ^ (n >> 12u)) * 0x297a2d39u;
    n = n ^ (n >> 15u);
    return f32(n >> 8u) / 16777216.0;
}

// x = the noise, 0 to 1; yz = its slope along the lattice's two axes.
fn wave_noise(q: vec2<f32>) -> vec3<f32> {
    let cell = floor(q);
    let f = q - cell;
    let i = vec2<i32>(cell);
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let du = 30.0 * f * f * (f * (f - 2.0) + 1.0);
    let a = wave_hash(i);
    let b = wave_hash(i + vec2<i32>(1, 0));
    let c = wave_hash(i + vec2<i32>(0, 1));
    let d = wave_hash(i + vec2<i32>(1, 1));
    let k = a - b - c + d;
    return vec3<f32>(
        a + (b - a) * u.x + (c - a) * u.y + k * u.x * u.y,
        du.x * ((b - a) + k * u.y),
        du.y * ((c - a) + k * u.x),
    );
}

// The yards across an octave's cell along the wind, at sea.
const WAVE_CELLS: array<f32, 5> = array<f32, 5>(11.0, 5.6, 2.9, 1.5, 0.8);
// The turn of each octave's lattice against the wind, as cosine and sine.
const WAVE_TURNS: array<vec2<f32>, 5> = array<vec2<f32>, 5>(
    vec2<f32>(0.966, 0.259), vec2<f32>(0.906, -0.423), vec2<f32>(0.819, 0.574),
    vec2<f32>(0.985, -0.174), vec2<f32>(0.707, 0.707),
);

// The long swell that lifts the sheet itself: x = its height in yards, yz = its slope along x
// and z. Smooth noise, two octaves, travelling.
fn swell(p: vec2<f32>, t: f32, calm: f32) -> vec3<f32> {
    let q0 = p / (27.0 * calm) + vec2<f32>(0.11 * t, 0.04 * t);
    let q1 = vec2<f32>(0.8 * p.x + 0.6 * p.y, -0.6 * p.x + 0.8 * p.y) / (15.0 * calm)
        + vec2<f32>(0.17 * t, -0.05 * t);
    let n0 = wave_noise(q0);
    let n1 = wave_noise(q1);
    let a0 = 0.34 * calm;
    let a1 = 0.16 * calm;
    let g1 = vec2<f32>(0.8 * n1.y - 0.6 * n1.z, 0.6 * n1.y + 0.8 * n1.z) / (15.0 * calm);
    return vec3<f32>(
        a0 * (n0.x - 0.5) + a1 * (n1.x - 0.5),
        a0 * n0.yz / (27.0 * calm) + a1 * g1,
    );
}

// xy = the surface's slope along x and z; z = its height, -1 to 1 roughly; w = how near a
// breaking crest this is, 0 to 1.
fn waves(p: vec2<f32>, t: f32, calm: f32, footprint: f32) -> vec4<f32> {
    var slope = vec2<f32>(0.0);
    var height = 0.0;
    var crest = 1.0;
    for (var i = 0; i < 5; i++) {
        let cell = WAVE_CELLS[i] * calm;
        // An octave too fine for the picture is worked out for nothing: far out most are.
        let keep = clamp(cell / (3.0 * footprint) - 0.33, 0.0, 1.0);
        if (keep <= 0.0) {
            if i < 2 {
                crest *= 0.6;
            }
            continue;
        }
        let turn = WAVE_TURNS[i];
        // Along the wind in x, along the crest in y, where a cell is 2.4 times as long.
        let along = turn.x * p.x + turn.y * p.y;
        let across = -turn.y * p.x + turn.x * p.y;
        let q = vec2<f32>(
            along / cell - 0.9 * t / sqrt(cell) + f32(i) * 7.3,
            across / (2.4 * cell) + 0.07 * t * f32(i + 1),
        );
        let n = wave_noise(q);
        // Folded into a ridge and squared: sharp crests, broad troughs.
        // The crest is rounded, the more the less of the wave a pixel shows: a sharp one is a
        // hard line that a coarse picture breaks into steps.
        let fold = 2.0 * n.x - 1.0;
        let soft = clamp(0.1 + 0.7 * footprint / cell, 0.1, 1.0);
        let bent = sqrt(fold * fold + soft * soft);
        let r = 1.0 - (bent - soft);
        let amp = 0.055 * cell * keep;
        let dr = -2.0 * (fold / bent) * vec2<f32>(n.y / cell, n.z / (2.4 * cell));
        let dh = amp * 2.0 * r * dr;
        slope += vec2<f32>(turn.x * dh.x - turn.y * dh.y, turn.y * dh.x + turn.x * dh.y);
        height += (r * r - 0.4) * keep * 0.4;
        if i < 2 {
            // The unrounded ridge: a rounded one is broad, and its foam was a blob yards wide.
            crest *= mix(0.6, 1.0 - abs(fold), keep);
        }
    }
    return vec4<f32>(slope, height, crest);
}

// How much of a breaking crest's foam lies at a place, 0 to 1: a lace of streaks along the wind
// that tears and closes, not a sheet. Where a pixel shows more than its threads, their mean.
fn lace(p: vec2<f32>, t: f32, footprint: f32) -> f32 {
    let a = wave_noise(vec2<f32>(0.94 * p.x + 0.34 * p.y, -0.34 * p.x + 0.94 * p.y)
        / vec2<f32>(0.55, 0.95) - vec2<f32>(0.5 * t, 0.0));
    let b = wave_noise(vec2<f32>(0.77 * p.x - 0.64 * p.y, 0.64 * p.x + 0.77 * p.y) / 0.24
        + vec2<f32>(0.3 * t, 0.4 * t));
    let threads = (1.0 - abs(2.0 * a.x - 1.0)) * (0.55 + 0.45 * b.x);
    return mix(smoothstep(0.42, 0.85, threads), 0.3, clamp(3.0 * footprint, 0.0, 1.0));
}

// The water's colour and alpha with the waves on it: `base` is the reference's combine.
// Where a point of the world lies on the picture (uv, y down); z under 0 behind the eye.
fn on_picture(p: vec3<f32>) -> vec3<f32> {
    let clip = view.clip_from_world * vec4<f32>(p, 1.0);
    let w = max(clip.w, 1.0e-4);
    return vec3<f32>(clip.x / w * 0.5 + 0.5, 0.5 - clip.y / w * 0.5, clip.w);
}

// The scene's distance from the eye at a place on the picture, the nearest texel's.
fn scene_far(uv: vec2<f32>) -> f32 {
    let size = vec2<f32>(textureDimensions(scene));
    return textureLoad(scene, vec2<i32>(min(uv * size, size - vec2<f32>(1.0))), 0).a;
}

// What the water mirrors along `r` from `start`: a march through the frame before the water,
// in steps that grow with the way, until the ray passes behind a surface; then the frame's
// colour there. rgb = that colour, a = how much of it holds (0: nothing met, or the place
// lies off the picture, and the sky's colour stays). `grain` moves the start, so the steps
// show as grain and not as bands.
fn mirrored(start: vec3<f32>, r: vec3<f32>, grain: f32) -> vec4<f32> {
    let eye = view.world_position.xyz;
    var pace = 1.1;
    var before = 0.0;
    var t = pace * (0.4 + grain);
    for (var i = 0; i < 16; i = i + 1) {
        let q = start + r * t;
        let at = on_picture(q);
        if (at.z <= 0.01 || at.x < 0.0 || at.x > 1.0 || at.y < 0.0 || at.y > 1.0) {
            break;
        }
        let far = scene_far(at.xy);
        if (far < 0.0) {
            break;
        }
        let behind = distance(q, eye) - far;
        // Behind a surface, and not by more than the step could have brought: what stands
        // far before the ray (a swimmer, a post in the foreground) is not in its way.
        if (behind > 0.0 && behind < pace * 2.5 + 0.5) {
            var near_t = before;
            var far_t = t;
            for (var k = 0; k < 4; k = k + 1) {
                let mid = (near_t + far_t) * 0.5;
                let m = start + r * mid;
                let mat = on_picture(m);
                if (distance(m, eye) > scene_far(mat.xy)) {
                    far_t = mid;
                } else {
                    near_t = mid;
                }
            }
            let hit = on_picture(start + r * far_t).xy;
            // Toward the picture's sides and its top the image fades: beyond them nothing
            // is known.
            let edge = smoothstep(0.0, 0.08, min(hit.x, 1.0 - hit.x)) * smoothstep(0.0, 0.1, hit.y);
            return vec4<f32>(textureSampleLevel(scene, scene_samp, hit, 0.0).rgb, edge);
        }
        before = t;
        pace = pace * 1.42;
        t = t + pace;
    }
    return vec4<f32>(0.0);
}

// Bevy's interleaved gradient noise.
fn grain_at(at: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(at, vec2<f32>(0.06711056, 0.00583715))));
}

fn waved(base: vec4<f32>, world_pos: vec3<f32>, ocean: bool, strength: f32, pixel: vec2<f32>, footprint: f32) -> vec4<f32> {
    let to_eye = view.world_position.xyz - world_pos;
    let dist = length(to_eye);
    let v = to_eye / max(dist, 0.001);
    var calm = 0.42;
    var rough = 0.45;
    var shine = 0.3;
    if ocean {
        calm = 1.0;
        rough = 1.0;
        shine = 1.0;
    }
    let t = anim_time();
    let wv = waves(world_pos.xz, t, calm, footprint);
    let sw = swell(world_pos.xz, t, calm);
    let n = normalize(vec3<f32>(
        -(wv.x * rough + sw.y),
        1.0,
        -(wv.y * rough + sw.z),
    ));
    let ndv = clamp(dot(n, v), 0.0, 1.0);
    // Schlick's mirror share of water, 2 % straight down and all of it at a flat angle.
    let mirror = (0.02 + 0.98 * pow(1.0 - ndv, 5.0)) * min(strength, 1.0);
    var r = reflect(-v, n);
    r.y = abs(r.y);
    var sky = mix(wow_light.fog_color.rgb, wow_light.sky_high.yzw, pow(clamp(r.y, 0.0, 1.0), 0.5));
    // The far shore, the trees and the houses in the water: the mirrored ray of a calmer
    // sheet (the fine waves would scatter the image to noise), marched through the frame.
    let n_image = normalize(vec3<f32>(
        -(wv.x * rough * 0.3 + sw.y),
        1.0,
        -(wv.y * rough * 0.3 + sw.z),
    ));
    var r_image = reflect(-v, n_image);
    r_image.y = abs(r_image.y);
    // Looked down on, water mirrors a fiftieth of what stands over it: the march is left out
    // where its image would not show, and comes in softly from there.
    let shows = smoothstep(0.03, 0.06, mirror);
    if (shows > 0.0) {
        let image = mirrored(world_pos, r_image, grain_at(pixel));
        sky = mix(sky, image.rgb, image.a * shows);
    }
    let to_light = -normalize(wow_light.light_sun.xyz);
    let rl = max(dot(r, to_light), 0.0);
    // Sparks where a wave's facet mirrors the sun. Where the waves are too fine for the screen
    // their sparks run together into the sun's path: narrow to the sides, long toward the eye.
    var flat_r = reflect(-v, vec3<f32>(0.0, 1.0, 0.0));
    let side = dot(normalize(flat_r.xz), normalize(to_light.xz));
    let rise = flat_r.y - to_light.y;
    let toward = max(side, 0.0);
    // The path shows on the facets that lean toward the sun, so the waves break it up.
    let lean = smoothstep(-0.02, 0.07, dot(wv.xy * rough + sw.yz, normalize(to_light.xz)));
    let path = pow(toward, 1400.0) * exp(-rise * rise * 9.0) * (0.2 + 1.5 * lean);
    // The sparks keep to a fan about the sun's path, wider near the eye.
    let fan = pow(toward, 90.0);
    let sun_colour = water::sun_colour(
        wow_light.light_spec.rgb,
        wow_light.light_diffuse.rgb,
        wow_light.grade.x,
    );
    let glitter = min(
        sun_colour * (3.4 * pow(rl, 420.0) * fan + 0.05 * pow(rl, 30.0) + 2.0 * shine * path),
        vec3<f32>(0.85),
    );
    // Crests a little lighter, troughs a little darker, as light gathers and thins in them.
    let body = base.rgb * (1.0 + 0.22 * wv.z * strength);
    var rgb = mix(body, sky, mirror * (0.6 + 0.3 * shine)) + glitter * strength;
    // At sea the highest crests break into flecks of foam, lit like the land.
    if ocean {
        let lit = clamp(
            wow_light.light_ambient.rgb + wow_light.light_diffuse.rgb * 0.6,
            vec3<f32>(0.0),
            vec3<f32>(1.0),
        );
        // The lace is worked out on the crests alone, the few places that show it.
        let breaking = smoothstep(0.76, 0.94, wv.w);
        if (breaking > 0.0) {
            rgb = mix(rgb, lit, breaking * lace(world_pos.xz, t, footprint)
                * 0.6 * min(strength, 1.0));
        }
    }
    var alpha = mix(base.a, 1.0, mirror);
    // The shore: where the ground lies close under the sheet along the eye's ray, a line of
    // foam that the swell moves up and down the sand. Near the eye alone: the frame's
    // distances are too coarse far out.
    let bed = textureSampleLevel(scene, scene_samp, pixel / view.viewport.zw, 0.0).a;
    if (bed >= 0.0) {
        // The ground's depth under the sheet, not the ray's way through the water: seen from
        // above a ray's way is the depth itself, and a shoal a yard under the sheet was foam
        // all over. A hand's breadth at the waterline, a little more as the swell runs up,
        // and broken by the waves, so it is a ragged line and no flat band.
        let under = max(bed - dist, 0.0) * clamp(abs(v.y), 0.15, 1.0);
        let reach = 0.1 + 0.22 * calm * (0.5 + 0.5 * wv.w);
        let edge = 1.0 - smoothstep(0.0, reach, under);
        let foam = edge * smoothstep(0.25, 0.7, wv.w + 0.6 * edge)
            * (1.0 - smoothstep(90.0, 220.0, dist))
            * min(strength, 1.0);
        let lit = clamp(
            wow_light.light_ambient.rgb + wow_light.light_diffuse.rgb * 0.6,
            vec3<f32>(0.0),
            vec3<f32>(1.0),
        );
        rgb = mix(rgb, lit, foam * 0.45);
        alpha = max(alpha, foam * 0.55);
    }
    // Toward the far-clip wall the sheet passes into the look a far view's water has behind it.
    let wall = wow_light.fog_params.w;
    let eye_z = -(view.view_from_world * vec4<f32>(world_pos, 1.0)).z;
    if (wall > 0.0 && eye_z > 0.5 * wall) {
        let far = water::from_afar(
            base,
            v,
            to_light,
            wow_light.fog_color.rgb,
            wow_light.sky_high.yzw,
            sun_colour,
            ocean,
            strength,
            water::glints(world_pos.xz, t, footprint),
        );
        return mix(vec4<f32>(rgb, alpha), far, smoothstep(0.5, 0.96, eye_z / wall));
    }
    return vec4<f32>(rgb, alpha);
}

@fragment
fn fragment(in: LiquidVsOut) -> @location(0) vec4<f32> {
    // The far-clip wall, as terrain and models: discard beyond `fog_params.w` (0 disables it).
    if (wow_light.fog_params.w > 0.0) {
        let clip_z = -(view.view_from_world * vec4<f32>(in.world_position.xyz, 1.0)).z;
        if (clip_z > wow_light.fog_params.w) {
            discard;
        }
    }

    // The animated frame; `view.mip_bias` is the render-scale LOD compensation, 0 at native.
    let detail = textureSampleBias(
        frames,
        frames_samp,
        apply_scroll(in.uv),
        frame_layer(),
        view.mip_bias,
    );

    // Magma/slime: the sheet is the opaque body, unmodulated (the ADT vertex has no colour, the WMO
    // one is `0xffffffff`) and unlit (lighting off on both paths), but fogged.
    if (w.kind.x > 0.5) {
        return vec4<f32>(apply_fog(detail.rgb, in.world_position.xyz, in.room_fog, in.bank), 1.0);
    }

    // V, from the authored depth byte CPU-side: clamp(byte/42) on river/lake (LUT `0xc81768`,
    // `0x68d790`, saturating near 5 yd), clamp(byte/255) on ocean (LUT `0xc7fcd8`,
    // `0x68d690`), both built in `0x68c4c0`. One V indexes colour and alpha alike.
    let depth = clamp(in.depth, 0.0, 1.0);
    var shallow = wow_light.water_river[0];
    var deep = wow_light.water_river[1];
    if (w.kind.y > 0.5) {
        shallow = wow_light.water_ocean[0];
        deep = wow_light.water_ocean[1];
    }
    // ---- The WMO water arms: opacity is the per-vertex authored byte through the zone's linear
    // alpha ramp, carried in `in.depth`.
    let vtx_alpha = mix(shallow.w, deep.w, depth);
    if (w.path.x > 1.5) {
        // ---- WMO interior (`0x6b6420`): fixed-function whatever the CVars (`[0xc9607c]` unread),
        // lighting off (`0x0e = 0`), fog on (`0x0f = 1`), combine preset `(0x1f, 3)`:
        //     rgb = clamp(Cf + Ct)      alpha = clamp(Af + At)
        // Cf is the pool's raw `MOMT.diffColor`; the vertex has no normal, so no sun and no sheen.
        // Preset 3 is `GL_ADD` through `GL_COMBINE` on both channels (`COMBINE_ALPHA` at
        // `0x85c2fc`), so the ripple adds to the pool's opacity rather than multiplying it.
        let body = clamp(in.vcolor.rgb + detail.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
        return vec4<f32>(
            apply_fog(body, in.world_position.xyz, in.room_fog, in.bank),
            clamp(vtx_alpha + detail.a, 0.0, 1.0),
        );
    }
    if (w.path.x > 0.5) {
        // ---- WMO exterior (`0x6b6630`): `Shaders\Pixel\MapObjExtWater0.bls` (bound `0x6b6654`),
        // the shader leg of the `[0xc9607c]` gate:
        //     rgb = primary.rgb + detail.rgb + secondary·detail.a      alpha = primary.a
        // No `+0.25`, which is the ADT program's own. Lighting is on (`0x0e` never set), so
        // primary = band · clamp(ambient + diffuse·max(N·L, 0)), the band one flat colour for
        // every nibble: the deep river row, `LightIntBand` sub-17 (`water_river[1]`), an immediate
        // at `0x6b66be`. A DayNight slot is not a sub: `0x6d64d0` moves sub-8 out to `+0x4c`, so
        // the kernel's slot 16 is sub-17.
        let n_ext = normalize(in.world_normal);
        let to_light_ext = -normalize(wow_light.light_sun.xyz);
        let primary_ext = clamp(
            wow_light.light_ambient.rgb + wow_light.light_diffuse.rgb
                * max(dot(n_ext, to_light_ext), 0.0),
            vec3<f32>(0.0),
            vec3<f32>(1.0),
        ) * deep.rgb;
        let rgb_ext = primary_ext + detail.rgb + in.secondary_vtx * detail.a;
        // Alpha is `fragment.color.primary` alone: the bound program bypasses the texture
        // environment, so the interior arm's `+ At` does not apply.
        return vec4<f32>(apply_fog(rgb_ext, in.world_position.xyz, in.room_fog, in.bank), vtx_alpha);
    }

    // The ADT arm. `primary`: the lit white vertex.
    let n = normalize(in.world_normal);
    let to_light = -normalize(wow_light.light_sun.xyz);
    let ndotl = max(dot(n, to_light), 0.0);
    let primary = clamp(
        wow_light.light_ambient.rgb + wow_light.light_diffuse.rgb * ndotl,
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );

    let secondary = in.secondary_vtx;

    // colorTex: the stage-0 depth swatch.
    var swatch = swatch_at(shallow, deep, depth, w.kind.y > 0.5);
    if (wow_light.wmo_fog_params.w > 0.0 && w.kind.y > 0.5) {
        swatch = water::shelving(swatch, shallow, deep, depth, wow_light.wmo_fog_params.w);
    }

    // The `ocean0_s.bls` combine.
    var rgb = primary * swatch.rgb + detail.rgb + (secondary + vec3<f32>(0.25)) * detail.a;

    // `colorTex.a`, over the same V as the colour: deeper water is more opaque.
    var alpha = swatch.w;

    // tortoise: the waves, the sky's mirror image and the glitter (`waterDetail`), before the fog.
    // The yards one pixel covers on the sheet, the longer of its two sides: farther, flatter
    // and at a smaller Render Scale, more. Taken here, outside the branch, as slopes must be.
    let across = in.world_position.xz;
    let footprint = max(length(dpdx(across)), length(dpdy(across)));
    if (wow_light.wmo_fog_params.w > 0.0) {
        let wet = waved(
            vec4<f32>(rgb, alpha),
            in.world_position.xyz,
            w.kind.y > 0.5,
            wow_light.wmo_fog_params.w,
            in.clip_position.xy,
            footprint,
        );
        rgb = wet.rgb;
        alpha = wet.a;
    }

    rgb = apply_fog(rgb, in.world_position.xyz, in.room_fog, in.bank);

    // Raw gamma out; alpha blends in gamma space like the reference's bytes.
    return vec4<f32>(rgb, alpha);
}
